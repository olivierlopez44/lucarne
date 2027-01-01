# Développement

Fonctionnement interne, compilation, installeurs et tests. Pour l'utilisation, voir le [guide](guide.md).

## Fonctionnement

| Partie | Technique |
|---|---|
| Connexion | `russh` (Rust pur, chiffrement `ring`) |
| Terminal | canal shell avec PTY `xterm-256color`, affiché par `iced_term` (moteur d'Alacritty) |
| Lister un dossier | petit script `sh` + `ls -ldn` sur un canal exec |
| Envoyer | `cat > fichier.lucarne-part`, puis `mv` sur `fichier` (lien symbolique suivi), puis `md5sum` |
| Récupérer | `cat fichier` |
| Copier d'une cible à l'autre | `cat fichier` sur l'une, relié en mémoire à l'envoi vers l'autre |
| Dossier de petits fichiers | `tar` dans un seul canal, dans les deux sens (`cat` en secours) |
| Rebond | canal `direct-tcpip` de la connexion au relais |
| Récupérer un dossier | `find` + `stat` (un seul appel, BusyBox compris) pour l'arborescence, puis `cat` de 4 fichiers à la fois |
| Port série | `serialport`, sur un fil par onglet qui rouvre le port quand il revient |
| Écran VNC | client RFB 3.3 à 3.8 maison (Raw, CopyRect, Hextile, Zlib, Tight, ZRLE), TLS par `rustls` avec certificat, et par un petit client TLS 1.2 maison sans certificat (`rustls` ne gère pas ce mode), dessiné dans un `canvas` d'iced ; l'image suivante n'est demandée qu'une fois la précédente affichée |
| Écran RDP | [IronRDP](https://github.com/Devolutions/IronRDP) pour le protocole, TLS par `rustls`, NLA par NTLM ; mêmes onglet, questions et `canvas` que le VNC. Touches envoyées en codes de clavier PC : le serveur applique la disposition |
| Terminal local | PTY du système (ConPTY sous Windows), via `iced_term` |
| Suivre le `cd` du terminal | après chaque Entrée, un petit script lit `/proc` : le shell est le processus de la même connexion SSH qui a un terminal, et son dossier est `/proc/<programme au premier plan>/cwd` |

Les commandes partent avec `LC_ALL=C` (messages d'erreur reconnus quelle que soit la langue de la cible) et sont découpées sous 8000 octets : Dropbear en refuse de plus de 9000.

## Compiler

Prérequis : Rust stable (https://rustup.rs).

```
cargo run --release
```

Les sessions de l'ancien nom (TermCible) sont reprises automatiquement au premier lancement, sans toucher aux anciens fichiers.

Sous Linux, il faut les paquets de développement habituels d'une appli graphique : `libxkbcommon-dev libwayland-dev libfontconfig1-dev`.

### Exécutable Windows par GitHub Actions

`.github/workflows/ci.yml` tourne à chaque push sur `main` : tests (avec la cible SSH de test), puis `lucarne.exe` (compilé nativement sous Windows) et le binaire Linux, téléchargeables dans l'onglet **Actions** du dépôt, rubrique *Artifacts*.

Les actions GitHub y sont fixées par leur identifiant de commit. Pour en changer la version, reprendre celui de la nouvelle étiquette (`git ls-remote https://github.com/<action> 'refs/tags/v…*'`).

Pour une version à donner aux collègues :

```
git tag v0.1.0
git push origin v0.1.0
```

Une **Release** GitHub est créée avec :

- `lucarne_0.1.0_x64-setup.exe` : installeur Windows (pour l'utilisateur courant, sans droits admin, raccourci dans le menu Démarrer, désinstallation depuis « Programmes installés ») ;
- `lucarne-v0.1.0-windows-portable.exe` : le même programme sans installation ;
- `lucarne_0.1.0_amd64.deb`, l'AppImage et `lucarne-v0.1.0-linux` pour Linux.

Le numéro de version des installeurs vient de `version` dans `Cargo.toml` : le mettre à jour avant de poser le tag.

**Publier une Release la distribue** : les Lucarne installés (0.3.0 et suivants) la prennent à leur prochain démarrage (`src/update.rs`). Ils cherchent les fichiers finissant par `-windows-portable.exe`, `-linux` et `_x86_64.AppImage` : ne pas changer ces noms. Pour essayer une version sans la distribuer, prendre les *Artifacts* de la CI, sans poser de tag. Un programme compilé sur place (`target/`) n'est jamais remplacé.

### Installeurs (cargo-packager)

La configuration est dans `Cargo.toml` (`[package.metadata.packager]`). En local :

```
cargo install cargo-packager --locked
cargo packager --release --formats nsis            # Windows → target/packager/*-setup.exe
cargo packager --release --formats deb,appimage    # Linux
```

L'installeur Windows ne touche pas aux sessions (`%APPDATA%\lucarne`) ; à la désinstallation, une case (décochée par défaut) permet de les effacer. L'icône de l'exe vient de `assets/icon.ico`, intégrée par `build.rs`. Le logo se dessine dans `assets/icon.svg` (48 px et plus) et `assets/icon-small.svg` (16 à 32 px) ; `icon.png` (256 px), `logo.png` (64 px, affiché dans l'application) et `icon.ico` en sont les rendus.

### Exécutable Windows par la CI GitLab

`.gitlab-ci.yml` compile à chaque push :

- les tests ;
- `lucarne.exe` pour Windows (compilation croisée MinGW depuis un runner Linux Docker) ;
- le binaire Linux.

Les fichiers sont dans **Build > Artefacts** du pipeline. Sur un tag (ex. `v0.3.0`), l'exe Windows est gardé sans limite de durée : c'est le lien à donner aux collègues. Ils n'ont rien à installer.

Le runner doit pouvoir joindre `crates.io` et `static.rust-lang.org`. Sur un réseau fermé, il faut un miroir (`.cargo/config.toml` + `[source]`), ou bien lancer `cargo vendor` une fois et committer le dossier `vendor/`.

## Tests automatiques

```
cargo test                 # tout
cargo test sudo            # seulement les tests dont le nom contient « sudo »
cargo test -p iced_term    # ceux du terminal (dépendance modifiée)
```

289 tests, répartis en plusieurs groupes :

| Où | Quoi | Combien |
|---|---|---|
| `src/remote/` | Chemins, protection des noms pour le shell, tailles, messages d'erreur et de fin d'envoi, `known_hosts`, tri, droits valides, génération de clé, MD5 d'un fichier du PC, **noms adaptés à Windows** (collisions de casse comprises). Les **scripts shell réellement envoyés à la cible** sont exécutés avec `sh` et avec **BusyBox** : listage (noms difficiles, dates, droits), **listage récursif** d'un dossier, droits conservés, déplacement sudo, installation de clé sans doublon, **dossier du shell** (faux `/proc` : shell, programme au premier plan, connexion sans terminal). Chemins renvoyés par la cible qui tenteraient de sortir du dossier (`..`) refusés. **Archives `tar`** : relecture à l'identique, archive coupée ou hostile, extraction sur la cible, noms hostiles ignorés, envoi coupé sans dégât, **liste, recherche (noms masqués) et suppression dans `known_hosts`**, **comparaison et mise en place d'une synchronisation**. Face à une **fausse cible SSH** dans le même processus (`testutil.rs`) : disque plein, commandes trop longues, mauvais mot de passe sudo, gros collage, mot de passe demandé par question, fichier disparu pendant une récupération, **copie entre deux cibles** (erreurs du bon côté) ; et un serveur saturé qui raccroche | 58 |
| `src/snippets.rs` | Suivi de la ligne tapée (retour arrière, flèches, Tab, collage, Ctrl+C/L/U, accents), priorité des abréviations par portée, envoi multiligne, détection des commandes dangereuses (sans faux positifs comme `reboot.log`), raccourcis autorisés/refusés, doublons, lecture/écriture TOML | 7 |
| `src/monitor.rs` | Lecture de `/proc` (CPU, mémoire, réseau, `df` avec noms longs ou espaces, températures, processus aux noms avec parenthèses), calcul des % et débits, compteurs qui reculent après reboot, relevés tronqués ; **le script est réellement exécuté avec sh et BusyBox** | 9 |
| `src/session.rs`, `src/serial.rs`, `src/sshconfig.rs`, `src/sshedit.rs`, `src/local.rs`, `src/log.rs`, `src/history.rs`, `src/rate.rs`, `src/update.rs` | Sessions, anciens fichiers de config, fichiers du PC, **noms interdits sous Windows**, **choix du shell local**, **journal** (couleurs retirées, `\r`, UTF-8 coupé, horodatage), **historique** (lecture/écriture/filtre), **débit** (moyenne glissante, temps restant), **import de `~/.ssh/config`**, **écriture atomique, fichier des sessions illisible**, **port série** (débranché, repris, libéré ; pseudo-terminal sous Linux), **modification de `~/.ssh/config`** (reste du fichier identique à l'octet près, saisies piégées refusées), **mise à jour** (versions, empreinte exigée, remplacement du programme), **deux fenêtres ouvertes en même temps**, **manuel embarqué complet** | 57 |
| `src/vnc/` | **Client VNC** face à un serveur simulé : mot de passe (comparé à OpenSSL), TLS, certificat inconnu ou changé, jamais de retour en clair en silence, **TLS sans certificat contre le vrai OpenSSL** (chaque chiffrement, données altérées), chaque encodage d'image, données quelconques sans plantage, clavier et souris | 14 |
| `src/rdp/` | **Client RDP** face au serveur d'IronRDP, dans le même processus : certificat, mot de passe (NLA), image, changement de taille, clavier, souris, presse-papiers. Jamais essayé contre un vrai Windows | 6 |
| `src/app/tests.rs`, `src/view/`, `src/fit.rs`, `src/style.rs` | Logique de l'interface sans fenêtre : sélection, glisser, fiche, onglets, reconnexion, sudo, **raccourcis** (dont Tab), notifications, tri, clic droit, thème, zoom, groupes, diffusion, journal, **2ᵉ onglet / duplication**, **relevés de performances**, **récupération de dossiers**, **débit**, **terminal local**, **envoi par lot** (une ligne d'historique par fichier), **conflits d'édition**, **suivi du terminal**, construction de la vue, **relais**, **annulation, fermeture à confirmer**, **onglet série**, **écran Dossier .ssh**, **bandeau de mise à jour**, **recherche dans le terminal, tunnels, synchronisation**, **onglet VNC** (questions, reconnexion, touches relâchées, souris), **onglet RDP** (fiche, taille, codes clavier, fin de session), **liste des transferts** (parallèles, même fichier, annulation, refus sudo), **filtre et clavier dans les fichiers, onglets rouverts, commande à la connexion**, **modifications non envoyées, réponses en retard, Échap** (contre la fausse cible SSH), **contraste des deux thèmes**, **gros dossiers**, **copie vers un autre onglet** | 105 |
| `tests/ssh.rs` | **Contre une vraie cible SSH sans SFTP** : clé, mot de passe, clé d'hôte inconnue ou changée, coupure, PTY, listage, envoi 3 Mo + MD5, binaire en cours d'exécution écrasé, refus diagnostiqué, sudo, **assistant clé**, **relevés de performances via SSH**, **récupération d'un dossier entier en parallèle** (MD5 comparé, dossier vide recréé, lien ignoré), **dossier root refusé puis récupéré via sudo**, **envoi de plusieurs éléments en un lot** (MD5 de chaque fichier, `md5sum` distant), **dossier du shell suivi** (`cd`, programme au premier plan), **connexion par un relais**, **300 petits fichiers par `tar`** dans les deux sens, **24 transferts annulés** sans dégât, **tunnel** (ouvert, refusé, port pris puis libéré), **synchronisation** (différences seulement, dossier root via sudo), **copie d'une cible à l'autre** (source coupée ou illisible, sens croisés, dossier root) | 30 |
| `tests/vnc.rs` | **Contre un vrai TigerVNC** (`Xvnc`) : mot de passe refusé puis accepté, en clair, sous TLS et sous TLS sans certificat, empreinte identique à celle d'`openssl`, première image, clavier et souris | 3 |

Les tests d'intégration ont besoin d'une cible de test. Le script la monte en local (Debian/Ubuntu, en root : conteneur ou VM jetable) :

```
sudo bash tests/support/setup_target.sh
source /tmp/lucarne-target/env
cargo test --test ssh --test vnc
```

Sans ces variables d'environnement, les tests d'intégration s'affichent « ignoré » et passent, pour que `cargo test` marche partout. La CI monte cette cible et lance **tous** les tests à chaque push.

La config des tests est isolée : la variable `LUCARNE_CONFIG_DIR` déplace le fichier des sessions. Elle sert aussi pour une version portable, par exemple sur une clé USB.

## Test de la partie fichiers sans interface

```
cargo run --example selftest -- 192.168.1.50 22 root C:\Users\moi\.ssh\id_ed25519
```

Ce test crée un dossier de test, envoie un fichier de 3 Mo (avec contrôle MD5) et une arborescence, récupère le fichier, compare les octets, renomme, puis supprime le dossier. Pour une authentification par mot de passe, remplace la clé par `-` et ajoute le mot de passe en dernier argument.

## Manuel

`docs/manuel/index.html` est le manuel ouvert par le bouton « Manuel ». `build.rs` l'embarque avec ses images dans l'exécutable (environ 5 Mo), et Lucarne l'écrit sur le disque au clic : dans le cache de l'utilisateur sous Windows, dans `Documents/Lucarne/manuel` sous Linux, car un navigateur installé par snap ne lit pas les dossiers cachés.

Ses films montrent la vraie interface, dessinée sans fenêtre avec des données inventées (`src/app/manuel.rs`). À refaire quand l'interface change :

```
cargo test --bin lucarne manuel -- --ignored             # tous (plusieurs minutes)
cargo test --bin lucarne manuel::sudo -- --ignored       # un seul
cargo test --bin lucarne manuel::captures -- --ignored   # images du README (docs/captures)
```

Pour en ajouter un : un bloc `film!` dans `manuel.rs`, puis `<figure data-film="nom">` dans la page. Un test vérifie que la page et les images vont ensemble.

## Dépendance modifiée

`vendor/iced_term` est une copie d'iced_term 0.8 (licence MIT), branchée via `[patch.crates-io]`. J'y ai ajouté :

- un terminal alimenté par un flux distant (`Terminal::new_remote`, `RemoteInput`) au lieu d'un PTY local ;
- `ClearAll` (écran + historique), `Paste` (avec « bracketed paste ») et `selection_text()` ;
- le redimensionnement forcé quand le terminal est remplacé au même endroit (reconnexion) ;
- la recherche (`Terminal::search`) et le surlignage des résultats ;
- une correction : le texte gras était assombri, et le texte atténué passait en gras ;
- la sortie du shell ne bloque plus l'interface : file sans limite et réveils regroupés (le programme se figeait sur une sortie binaire) ;
- seules les lignes visibles sont recopiées à chaque événement, pas tout l'historique ;
- Ctrl+Maj+C / V passent par le même chemin que le menu (`selection_text()`, « bracketed paste ») ;
- une sélection dont le bouton est relâché hors du terminal se termine (elle restait collée au curseur) ;
- le flux d'événements d'un terminal supprimé se termine au lieu de paniquer.

## Organisation du code

| Dossier / fichier | Rôle |
|---|---|
| `src/remote/` | Connexion SSH et opérations sur la cible : `mod.rs` (connexion, listage, écritures, sudo), `transfer.rs` (envois, récupérations, MD5), `archive.rs` (dossiers par `tar`), `between.rs` (copie d'une cible à l'autre), `cwd.rs` (dossier du shell), `hosts.rs` (`known_hosts`), `keys.rs` (assistant clé), `sync.rs` (synchronisation d'un dossier), `tunnel.rs` (tunnels) |
| `src/local.rs`, `session.rs`, `serial.rs`, `sshconfig.rs`, `sshedit.rs`, `snippets.rs`, `monitor.rs`, `history.rs`, `log.rs`, `rate.rs`, `update.rs` | Fichiers du PC, sessions et préférences, port série, import OpenSSH et modification de `config`, commandes favorites, performances, historique, journal, débit, mise à jour |
| `src/vnc/` | Client VNC : `mod.rs` (connexion, mot de passe, échanges), `tls.rs` (certificat retenu), `anon.rs` (TLS sans certificat), `decode.rs` (images) |
| `src/rdp/` | Client RDP : connexion, erreurs en français, écran, clavier, souris, presse-papiers |
| `src/app/` | État et logique de l'interface (modèle Elm d'iced) : `mod.rs` aiguille chaque message vers le module de son domaine (`sessions`, `terminal`, `keys`, `snippets`, `monitor`, `connection`, `files`, `ops`, `transfers`, `edit`, `ssh`, `vnc`, `prefs`, `updates`) ; `state.rs` et `msg.rs` définissent les types ; `manuel.rs` dessine les films du manuel |
| `src/view/` | Affichage, un fichier par zone : barre latérale, terminal, fichiers, fiche, préférences, commandes, historique, performances, écran VNC et RDP |
| `src/style.rs`, `src/fit.rs` | Thèmes et icônes, noms coupés avec « … » |

Les modules `remote`, `local`, etc. forment la bibliothèque `lucarne`, testable sans fenêtre ; `app` et `view` forment l'exécutable.

## Style

Thèmes sombre et clair maison (`src/style.rs`, palettes `DARK` et `LIGHT`) : une seule couleur d'accent, bordures d'un pixel, icônes au trait. Polices intégrées, toutes sous licence libre : Inter (OFL), JetBrains Mono (OFL), Lucide (ISC).

