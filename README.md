# Lucarne

Un mini-MobaXterm en Rust : un terminal SSH à droite, l'explorateur de fichiers de la cible à gauche, avec envoi par glisser-déposer. Un terminal local (PowerShell…) est aussi disponible. **La cible n'a besoin que de SSH et d'un shell (BusyBox suffit) : pas de SFTP, pas de FTP, pas de scp.**

## Fonctions

**Connexion**
- **Une seule connexion SSH par onglet**, partagée par le terminal et les fichiers, donc un seul mot de passe. Le client `ssh` d'OpenSSH n'est plus nécessaire sur le PC.
- **Reconnexion automatique** : une coupure (reboot, câble, flash) est détectée en 8 à 10 s par keepalive. Lucarne retente toutes les 2 s, rouvre un shell et réaffiche le dossier courant. Pendant la coupure, l'ancien terminal reste visible avec un bandeau (boutons « Maintenant » / « Arrêter »).
- **Clé d'hôte** : à la première connexion, l'appli affiche l'empreinte SHA256 et attend ta confirmation. Si la clé a changé (carte reflashée), un bouton remplace l'ancienne ligne de `~/.ssh/known_hosts`, avec une copie `known_hosts.bak`. Le fichier reste compatible OpenSSH.
- Mot de passe ou phrase de passe gardés **en mémoire seulement**, pour la reconnexion. Jamais sur le disque.

**Sessions**
- Port, utilisateur, clé privée (bouton Parcourir, `~/` accepté) ou mot de passe, dossier de départ
- **Favoris** ★ et **groupes** (Labo, Banc d'essai, Client…), repliables
- **Recherche** sur le nom, l'hôte, l'utilisateur et le groupe
- Mode compact : une colonne d'icônes avec les favoris
- Cliquer sur une session déjà ouverte ramène à son onglet. Pour **une connexion de plus** sur la même cible : bouton ⊕ au survol, **Ctrl+clic** ou **clic molette**. Les onglets sont numérotés (« Banc (2) »).
- **Dupliquer** (icône copie au survol) : ouvre la fiche d'une copie (« … (copie) »), à modifier avant d'enregistrer
- **Tab / Maj+Tab** passent d'un champ à l'autre dans la fiche et les préférences

**Fichiers : cible en haut, PC en bas (comme WinSCP)**
- **Panneau « Ce PC »** sous les fichiers de la cible. Sa hauteur se règle avec le séparateur, et un bouton de la barre d'outils le masque ou l'affiche.
- **Glisser-déposer interne** d'un panneau à l'autre, dans les deux sens. Une vignette suit le curseur et la zone d'arrivée s'allume.
- **Double-clic** sur un fichier du PC : il est envoyé dans le dossier courant de la cible. Double-clic sur un fichier de la cible : il est récupéré dans le dossier PC du bas.
- Si un fichier existe déjà sur le PC, l'appli demande avant de le remplacer.
- Un fichier de la cible glissé **hors de la fenêtre** part vers l'explorateur Windows ou le bureau.
- **Dossiers de départ** (cible et PC) réglables dans la fiche. Avec l'option « Reprendre les derniers dossiers utilisés », activée par défaut, chaque session rouvre là où tu t'étais arrêté.
- **Sélection multiple** dans les deux panneaux, comme dans l'Explorateur : Ctrl+clic ajoute ou retire, Maj+clic sélectionne une plage. Une sélection se glisse, s'envoie (« Envoyer (n) » côté PC), se récupère ou se supprime d'un coup. Si des fichiers existent déjà sur le PC, l'appli propose « Tout remplacer », « Garder les miens » ou « Annuler ».
- **Modifier sur le PC** (icône crayon) : le fichier distant s'ouvre dans ton éditeur, et chaque enregistrement est renvoyé tout seul sur la cible, avec vérification MD5. La liste « En édition sur le PC » montre les fichiers suivis ; ✕ arrête le suivi. L'éditeur se choisit dans ⚙ Préférences (VS Code, Notepad++…). Par défaut, c'est le programme associé, ou le Bloc-notes s'il n'y en a pas.
- Les envois qui **écrasent** un fichier gardent ses droits : un script ou un binaire reste exécutable, un `.conf` en 640 reste en 640. L'écriture passe par un `.part` renommé à la fin, donc ça marche aussi pour un binaire en cours d'exécution.
- **Refus de lecture ou d'écriture** (connecté en `admin`, dossier appartenant à `root`) : l'appli explique la cause (« tu es connecté en *admin*, ce dossier appartient à *root* ») et propose « Passer par sudo » pour cette connexion, « Toujours pour cette session » (option enregistrée dans la fiche) ou « Annuler ». L'action refusée est rejouée automatiquement : envoi, récupération, modification sur le PC, nouveau dossier, renommage ou suppression.
  - Pour écrire via sudo, le fichier est envoyé dans un dossier temporaire de `/tmp` (MD5 vérifié), puis déplacé en root vers la bonne destination. S'il remplace un fichier, il garde ses droits et son propriétaire ; sinon, il prend le propriétaire du dossier. Le dossier temporaire est supprimé ensuite.
  - Pour lire via sudo : `sudo cat`.
  - Mot de passe sudo : avec une session à mot de passe, le mot de passe de connexion est essayé d'abord. Sinon, l'appli le demande une fois et le garde en mémoire pour la connexion, jamais sur le disque. Il passe par l'entrée standard de sudo, jamais sur la ligne de commande.
  - La liste des dossiers n'utilise pas sudo.
- Navigation : double-clic, ↑, barre de chemin
- **Envoi par glisser-déposer** depuis l'explorateur, fichiers et dossiers, avec progression et file d'attente
- **Récupération de dossiers entiers** : glisser un dossier de la cible vers « Ce PC » (ou vers l'Explorateur Windows), bouton Récupérer, clic droit « Récupérer le dossier dans le PC ». L'arborescence est recréée sur le PC, dossiers vides compris. Si le dossier existe déjà sur le PC, l'appli demande avant de fusionner. Les liens symboliques sont ignorés et comptés dans le message de fin. Sans panneau « Ce PC », l'appli demande le dossier de destination.
- **Transferts en parallèle** : les fichiers d'un dossier, envoyé comme récupéré, passent **4 à la fois**, chacun sur son propre canal de la même connexion SSH. Pour beaucoup de petits fichiers, les allers-retours (ouverture du canal, `cat`, `md5sum`) se recouvrent au lieu de s'additionner. Un sous-dossier illisible arrête la récupération avec le diagnostic habituel et la proposition sudo, au lieu de laisser une copie incomplète.
- **Débit affiché** pendant le transfert, à côté du pourcentage : vitesse sur les 3 dernières secondes et temps restant (`45 % · 11.8 Mo/s · reste 12 s`). Le message de fin et l'historique donnent la **vitesse moyenne** (`… · MD5 vérifié ✓ · 10.4 Mo/s`).
- **Vérification MD5** après chaque envoi : le MD5 est calculé pendant l'envoi et comparé à `md5sum` sur la cible. Si la cible n'a pas `md5sum`, l'envoi est signalé « non vérifié ».
- Récupérer, renommer, nouveau dossier, supprimer (avec confirmation)

- **Clic droit sur un fichier** — côté cible : Récupérer, Modifier sur le PC, Renommer (F2), Droits…, Copier le chemin, Supprimer (Suppr). Côté PC : Envoyer vers la cible, Ouvrir, Afficher dans l'explorateur, Copier le chemin.
- **Droits…** : champ en ligne prérempli avec les droits actuels, octal (`755`) ou symbolique (`u+x`, `go-w`), sur un ou plusieurs fichiers. Passe par sudo si besoin, comme le reste.
- **Tri** par nom, taille ou date en cliquant sur l'en-tête (2ᵉ clic : ordre inverse) ; dossiers toujours en tête ; tri mémorisé par panneau. Colonne **Modifié** (masquée si le panneau est étroit).
- **Icônes par type** : source C/C++/Rust/Python, script, config, archive, image, journal, binaire, exécutable (droit `x`).

**Terminal**
- **Clic droit** : menu Copier (sélection) / Coller / Tout effacer (écran + historique)
- **Barre de défilement** fine à droite dès qu'il y a de l'historique ; on peut la glisser
- Les noms trop longs (fichiers, sessions, onglets, chemins de l'historique) sont **coupés avec « … »** en gardant la fin et l'extension (`Mission.Imp…x264.mkv`) ; le nom complet s'affiche au survol
- **Journal de session** (bouton ⊙ Journal au-dessus du terminal) : tout ce qui s'affiche est écrit dans un fichier texte, **une ligne = une heure** (`[2026-12-19 00:08:30] diffusion: vm 6821`). Couleurs et séquences d'échappement retirées, retours chariot (barres de progression) gérés. Un dossier par session, un fichier par démarrage : `Documents/Lucarne/journaux/<session>/<date>.log`. Badge **REC** sur l'onglet. Option « Enregistrer automatiquement chaque session » et dossier réglables dans ⚙ Préférences. Une reconnexion est notée dans le journal.
- Panneaux redimensionnables, largeurs mémorisées

**Terminal local** (bouton « Terminal local » à côté de Diffusion, ou **Ctrl+Maj+L**)
- Un onglet avec un shell **sur ton PC**, sans connexion : PowerShell 7 (`pwsh`) s'il est installé, sinon Windows PowerShell (`$SHELL` sous Linux). À gauche, le panneau « Ce PC » s'ouvre sur ton dossier personnel ; un double-clic sur un fichier l'ouvre avec le programme associé.
- Autre shell possible dans ⚙ Préférences : `cmd.exe`, `wsl.exe`, `"C:\Program Files\Git\bin\bash.exe" --login -i`…
- Même confort que le terminal SSH : copier/coller, défilement, taille du texte, thème, commandes favorites (boutons, raccourcis, abréviations). `exit` affiche « Nouveau shell ».
- Pas de journal de session ni de diffusion pour le terminal local.

**Commandes favorites** (icône ⚡ en bas de la barre latérale, ou « + Commande favorite » au-dessus du terminal)
- Une commande = un nom, une ou plusieurs lignes, et en option :
  - un **raccourci clavier** : F1 à F12 (avec Ctrl/Alt/Maj si besoin), Alt+lettre ou Ctrl+Maj+lettre. On clique sur « Choisir une touche » puis on appuie dessus. Le terminal ne reçoit plus cette touche ; Ctrl+lettre et les lettres seules sont refusées pour ne pas casser la frappe ni Ctrl+C/Ctrl+R ;
  - une **abréviation** : on tape `toto` seul sur la ligne puis Entrée, Lucarne efface `toto` et envoie `shutdown -h now` à la place. Rien à configurer sur la cible, ça marche sur toutes. Par sécurité, elle ne se déclenche que si Lucarne est sûr de ce qui est tapé : après une flèche, Tab, un collage ou Ctrl+R, la ligne part telle quelle. Pas de développement dans vi, nano, top, less (programmes plein écran).
- **Pour** toutes les sessions, un groupe, ou une seule session. Si deux commandes ont la même abréviation, celle de la session passe avant celle du groupe, puis « toutes ».
- Boutons au-dessus du terminal (clic droit : modifier). En **diffusion**, la commande part sur toutes les cibles cochées.
- **Confirmation** à la demande, et **toujours** pour ce qui arrête, efface ou reflashe : `shutdown`, `reboot`, `halt`, `poweroff`, `mkfs`, `dd … of=/dev/…`, `rm -rf /`, `fw_setenv`, `flash_erase`, `sysupgrade`… Un bandeau affiche la commande et les cibles visées ; Annuler efface l'abréviation tapée.
- Option « Appuyer sur Entrée » décochée : la commande est juste écrite, à compléter (ex. `journalctl -u `).

**Performances de la cible** (comme la barre de MobaXterm)
- Sous le terminal : courbe CPU, **CPU %**, **mémoire** utilisée/totale, **disque** principal, **débit réseau** ↓/↑ (hors `lo`), **température** la plus haute si la cible en expose (`/sys/class/thermal`). Survole un élément pour sa légende.
- **Clic sur la barre → vue détaillée** à la place du terminal (qui continue de tourner) : nom de la cible, noyau, durée depuis le démarrage, charge 1/5/15 min, nombre de processus ; une jauge **par cœur** ; mémoire, cache et swap ; tous les **disques** réels ; chaque **interface réseau** avec débit et total ; toutes les **températures** ; **liste des processus** (PID, nom, état, CPU %, mémoire, threads), triable par CPU, mémoire, PID ou nom. ✕ ou nouveau clic sur la barre pour revenir.
- Aucun outil à installer sur la cible : un seul petit script lit `/proc`, `/sys` et `df`, via la connexion déjà ouverte, **toutes les 2 s et seulement pour l'onglet affiché**. La liste des processus n'est lue que quand le détail est ouvert. Marche sous BusyBox (noyaux anciens sans `MemAvailable` compris).
- CPU des processus en % d'un cœur, comme htop (200 % = deux cœurs pleins). Mémoire des processus calculée avec des pages de 4 Ko.
- Désactivable dans ⚙ Préférences.

**Plusieurs cibles à la fois**
- Bouton **⧉** à côté d'un groupe : ouvre toutes ses sessions d'un coup (sans doublon si déjà ouvertes).
- **Diffusion** (en haut à droite) : une case apparaît sur chaque onglet. Tout ce que tu tapes dans le terminal actif (et ce que tu colles) part aussi dans les onglets cochés. La barre propose en plus une ligne « Commande pour toutes les cibles » + Entrée. Une notification indique à combien de cibles la commande est partie.

**Confort**
- **Thème clair / sombre** (☀/☾ en bas de la barre latérale), terminal compris.
- **Taille de l'interface** (Ctrl + / Ctrl − / Ctrl 0, de 70 à 180 %) et **taille du texte du terminal**, dans ⚙ Préférences.
- **Notifications** en bas à droite (envoi terminé + MD5, erreurs…), qui disparaissent seules (les erreurs restent plus longtemps). Remplacent la ligne d'état.
- **Historique des transferts** (icône horloge) : date, cible, sens (envoi / récupération / édition), chemin, taille, **MD5**, résultat. Filtre sur nom, cible, chemin ou début de MD5. Fichier `historique.jsonl` à côté de `sessions.toml`.
- **Assistant clé SSH** dans la fiche : mot de passe de la cible → Lucarne crée `~/.ssh/lucarne_ed25519` (si aucune clé n'est choisie), l'ajoute à `~/.ssh/authorized_keys` de la cible (sans doublon, droits 700/600, marche sous BusyBox), **vérifie** la connexion par clé puis bascule la session en mode clé. Le mot de passe n'est pas gardé.
- **À propos** (ⓘ) : version, liste des raccourcis, licences, accès aux dossiers de configuration et des journaux. Icône d'application.

**Raccourcis clavier**

| Touche | Action |
|---|---|
| Ctrl+T | Nouvelle session |
| Ctrl+Maj+L | Terminal local (shell du PC) |
| Ctrl+W | Fermer l'onglet |
| Ctrl+Tab / Ctrl+Maj+Tab | Onglet suivant / précédent |
| Ctrl+F | Rechercher une session |
| F2 | Renommer |
| Suppr | Supprimer la sélection (avec confirmation) |
| F5 | Actualiser cible + PC |
| Ctrl+A | Tout sélectionner (dernier panneau cliqué) |
| Ctrl + / Ctrl − / Ctrl 0 | Taille de l'interface (Ctrl+à en AZERTY) |
| Échap | Fermer menu, boîte, fiche |
| Tab / Maj+Tab | Champ suivant / précédent (hors terminal) |

Quand le terminal a le clavier, Ctrl+T, Ctrl+W, Ctrl+F, Ctrl+A et Suppr restent au shell (nano, readline…) : utilise alors **Ctrl+Maj+T / W / F**, qui marchent partout.

## Fonctionnement

| Partie | Technique |
|---|---|
| Connexion | `russh` (Rust pur, chiffrement `ring`) |
| Terminal | canal shell avec PTY `xterm-256color`, affiché par `iced_term` (moteur d'Alacritty) |
| Lister un dossier | petit script `sh` + `ls -ldn` sur un canal exec |
| Envoyer | `cat > fichier.part && mv fichier.part fichier`, puis `md5sum` |
| Récupérer | `cat fichier` |
| Récupérer un dossier | `find` + `stat` (un seul appel, BusyBox compris) pour l'arborescence, puis `cat` de 4 fichiers à la fois |
| Terminal local | PTY du système (ConPTY sous Windows), via `iced_term` |

## Compiler

Prérequis : Rust stable (https://rustup.rs).

```
cargo run --release
```

Les sessions de l'ancien nom (TermCible) sont reprises automatiquement au premier lancement, sans toucher aux anciens fichiers.

Sous Linux, il faut les paquets de développement habituels d'une appli graphique : `libxkbcommon-dev libwayland-dev libfontconfig1-dev`.

### Exécutable Windows par GitHub Actions

`.github/workflows/ci.yml` tourne à chaque push sur `main` : tests (avec la cible SSH de test), puis `lucarne.exe` (compilé nativement sous Windows) et le binaire Linux, téléchargeables dans l'onglet **Actions** du dépôt, rubrique *Artifacts*.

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

### Installeurs (cargo-packager)

La configuration est dans `Cargo.toml` (`[package.metadata.packager]`). En local :

```
cargo install cargo-packager --locked
cargo packager --release --formats nsis            # Windows → target/packager/*-setup.exe
cargo packager --release --formats deb,appimage    # Linux
```

L'installeur Windows ne touche pas aux sessions (`%APPDATA%\lucarne`) ; à la désinstallation, une case (décochée par défaut) permet de les effacer. L'icône de l'exe vient de `assets/icon.ico`, intégrée par `build.rs`.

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
```

128 tests, répartis en plusieurs groupes :

| Où | Quoi | Combien |
|---|---|---|
| `src/remote.rs` (`mod tests`) | Chemins, protection des noms pour le shell, tailles, messages d'erreur, `known_hosts`, tri, droits valides, génération de clé. Les **scripts shell réellement envoyés à la cible** sont exécutés avec `sh` et avec **BusyBox** : listage (noms difficiles, dates, droits), **listage récursif** d'un dossier, droits conservés, déplacement sudo, installation de clé sans doublon. Chemins renvoyés par la cible qui tenteraient de sortir du dossier (`..`) refusés | 27 |
| `src/snippets.rs` | Suivi de la ligne tapée (retour arrière, flèches, Tab, collage, Ctrl+C/L/U, accents), priorité des abréviations par portée, envoi multiligne, détection des commandes dangereuses (sans faux positifs comme `reboot.log`), raccourcis autorisés/refusés, doublons, lecture/écriture TOML | 7 |
| `src/monitor.rs` | Lecture de `/proc` (CPU, mémoire, réseau, `df` avec noms longs ou espaces, températures, processus aux noms avec parenthèses), calcul des % et débits, compteurs qui reculent après reboot, relevés tronqués ; **le script est réellement exécuté avec sh et BusyBox** | 9 |
| `src/session.rs`, `src/local.rs`, `src/log.rs`, `src/history.rs`, `src/rate.rs` | Sessions, anciens fichiers de config, fichiers du PC, **choix du shell local**, **journal** (couleurs retirées, `\r`, UTF-8 coupé, horodatage), **historique** (lecture/écriture/filtre), **débit** (moyenne glissante, temps restant) | 26 |
| `src/main.rs`, `src/view.rs` | Logique de l'interface sans fenêtre : sélection, glisser, fiche, onglets, reconnexion, sudo, **raccourcis** (dont Tab), notifications, tri, clic droit, thème, zoom, groupes, diffusion, journal, **2ᵉ onglet / duplication**, **relevés de performances**, **récupération de dossiers**, **débit**, **terminal local**, construction de la vue | 40 |
| `tests/ssh.rs` | **Contre une vraie cible SSH sans SFTP** : clé, mot de passe, clé d'hôte inconnue ou changée, coupure, PTY, listage, envoi 3 Mo + MD5, binaire en cours d'exécution écrasé, refus diagnostiqué, sudo, **assistant clé**, **relevés de performances via SSH**, **récupération d'un dossier entier en parallèle** (MD5 comparé, dossier vide recréé, lien ignoré), **dossier root refusé puis récupéré via sudo** | 19 |

Les tests d'intégration ont besoin d'une cible de test. Le script la monte en local (Debian/Ubuntu, en root : conteneur ou VM jetable) :

```
sudo bash tests/support/setup_target.sh
source /tmp/lucarne-target/env
cargo test --test ssh
```

Sans ces variables d'environnement, les tests d'intégration s'affichent « ignoré » et passent, pour que `cargo test` marche partout. La CI GitLab monte cette cible et lance **tous** les tests à chaque push.

La config des tests est isolée : la variable `LUCARNE_CONFIG_DIR` déplace le fichier des sessions. Elle sert aussi pour une version portable, par exemple sur une clé USB.

## Test de la partie fichiers sans interface

```
cargo run --example selftest -- 192.168.1.50 22 root C:\Users\moi\.ssh\id_ed25519
```

Ce test crée un dossier de test, envoie un fichier de 3 Mo (avec contrôle MD5) et une arborescence, récupère le fichier, compare les octets, renomme, puis supprime le dossier. Pour une authentification par mot de passe, remplace la clé par `-` et ajoute le mot de passe en dernier argument.

## Dépendance modifiée

`vendor/iced_term` est une copie d'iced_term 0.8 (licence MIT), branchée via `[patch.crates-io]`. J'y ai ajouté :

- un terminal alimenté par un flux distant (`Terminal::new_remote`, `RemoteInput`) au lieu d'un PTY local ;
- `ClearAll` (écran + historique), `Paste` (avec « bracketed paste ») et `selection_text()` ;
- le redimensionnement forcé quand le terminal est remplacé au même endroit (reconnexion).

## Style

Thèmes sombre et clair maison (`src/style.rs`, palettes `DARK` et `LIGHT`) : une seule couleur d'accent, bordures d'un pixel, icônes au trait. Polices intégrées, toutes sous licence libre : Inter (OFL), JetBrains Mono (OFL), Lucide (ISC).

## Limites / suite possible

- Le glisser vers l'explorateur utilise la crate `drag` sous Windows et macOS. Il n'a pas pu être testé ici : à valider sur ton PC.
- Les transferts parallèles partagent une seule connexion SSH, donc un seul processus `sshd` côté cible : sur un gros fichier unique, le débit reste limité par le chiffrement sur un cœur de la cible. Plusieurs connexions en parallèle seraient la piste suivante.
- Plusieurs fichiers sélectionnés au premier niveau (« Envoyer (n) ») partent encore l'un après l'autre. Seul le contenu d'un dossier part en parallèle.
- Un nom de fichier de la cible interdit sous Windows (`:`, `*`, `?`…) arrête la récupération du dossier, avec le nom en cause dans le message.
- Édition : si le fichier est modifié sur la cible pendant que tu l'édites, ta version l'écrase (pas de détection de conflit).
- Le panneau ne suit pas encore le `cd` du terminal (piste : OSC 7 dans le prompt de la cible).
- Port série non géré.
