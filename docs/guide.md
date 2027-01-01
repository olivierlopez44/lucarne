# Guide de Lucarne

Le détail de chaque fonction. Pour une présentation rapide, voir le [README](../README.md). Pour apprendre par l'image, clique sur « Manuel » dans Lucarne (icône livre, en bas à gauche) : chaque geste y est montré en animation, sans connexion à Internet.

## Fonctions

**Connexion**
- **Une seule connexion SSH par onglet**, partagée par le terminal et les fichiers, donc un seul mot de passe. Le client `ssh` d'OpenSSH n'est plus nécessaire sur le PC.
- **Reconnexion automatique** : une coupure (reboot, câble, flash) est détectée en 8 à 10 s par keepalive. Lucarne retente toutes les 2 s, rouvre un shell et réaffiche le dossier courant. Pendant la coupure, l'ancien terminal reste visible avec un bandeau (boutons « Maintenant » / « Arrêter »).
- **Clé d'hôte** : à la première connexion, l'appli affiche l'empreinte SHA256 et attend ta confirmation. Si la clé a changé (carte reflashée), un bouton remplace l'ancienne ligne de `~/.ssh/known_hosts`, avec une copie `known_hosts.bak`. Le fichier reste compatible OpenSSH.
- Mot de passe ou phrase de passe gardés **en mémoire seulement**, pour la reconnexion. Jamais sur le disque.

- **Rebond SSH** (équivalent de `ProxyJump`) : dans la fiche, « Options avancées » → « Passer par un relais » choisit une autre session comme machine intermédiaire. Terminal, fichiers et reconnexion passent par elle. Le relais garde sa propre clé ou son propre mot de passe (demandé à part), et sa clé d'hôte est vérifiée comme celle de la cible. Une session qui sert de relais ne peut pas être supprimée, et Lucarne ne se connecte jamais en direct si le relais manque.
- **Tunnels** (équivalent de `ssh -L`) : dans la fiche, « Options avancées » → « + Tunnel » relie un port du PC à une adresse vue depuis la cible. Avec `8080 → 127.0.0.1:80`, l'interface web de la carte s'ouvre sur `http://localhost:8080` ; avec une autre adresse, on atteint une machine du réseau de la cible.
  - Ils s'ouvrent à la connexion et reviennent après une coupure. Chacun est affiché sous le nom de la session : rouge en cas de problème, avec la cause au survol. Un clic copie l'adresse.
  - Le port n'est ouvert que pour ce PC (`127.0.0.1`), pas pour le réseau. S'il est déjà pris, Lucarne réessaie toutes les 2 s. La cible doit autoriser les tunnels (`AllowTcpForwarding`).

**Sessions**
- **Rouvrir les sessions de la dernière fois** : au démarrage, un bouton rouvre les onglets qui étaient là à la fermeture (ou à l'arrêt brutal du PC). Rien ne se connecte sans ce clic. Le terminal local n'est pas compris.
- **Écran d'accueil** : sans onglet ouvert, tes dernières sessions et tes favoris sont proposés en cartes. Un clic connecte.
- **Commande lancée à chaque connexion** : dans la fiche, « Options avancées », par exemple `cd /opt/app && tail -f app.log`. Elle est tapée dans le terminal à l'ouverture, après chaque reconnexion et quand tu relances le shell. Elle est enregistrée en clair : n'y mets pas de mot de passe.
- **Import de `~/.ssh/config`** (« Nouvelle session » → « Importer ~/.ssh/config ») : une session par `Host` nommé, avec `HostName`, `Port`, `User`, `IdentityFile`, les valeurs communes des motifs (`Host *`) et `ProxyJump`. Relancer l'import n'ajoute que les nouvelles machines. Ce qui ne marcherait pas (`ProxyCommand`, plusieurs relais, `Include`, `Match`) est écarté et signalé.
- Port, utilisateur, clé privée (bouton Parcourir, `~/` accepté) ou mot de passe, dossier de départ
- **Favoris** ★ et **groupes** (Labo, Banc d'essai, Client…), repliables
- **Recherche** sur le nom, l'hôte, l'utilisateur et le groupe
- Mode compact : une colonne d'icônes avec les favoris
- Cliquer sur une session déjà ouverte ramène à son onglet. Pour **une connexion de plus** sur la même cible : bouton ⊕ au survol, **Ctrl+clic** ou **clic molette**. Les onglets sont numérotés (« Banc (2) »).
- **Dupliquer** (icône copie au survol) : ouvre la fiche d'une copie (« … (copie) »), à modifier avant d'enregistrer
- **Tab / Maj+Tab** passent d'un champ à l'autre dans la fiche et les préférences
- Option **« Le panneau de fichiers suit le terminal »** (désactivée par défaut) : après un `cd` dans le terminal, le panneau de la cible va dans le même dossier. Rien à configurer sur la cible. Le panneau ne bouge pas pendant une saisie (nouveau dossier, renommage, droits) ; au démarrage, il garde son dossier de départ jusqu'au premier `cd`.

**Port série** (« Nouvelle session » → « Port série »)
- Pour la console de boot, U-Boot ou une cible sans réseau : port (détectés avec le nom de l'adaptateur USB, ou tapé à la main), vitesse libre, bits, parité, contrôle de flux. Par défaut 115200 8N1.
- **Débrancher ou couper la carte ne fait rien perdre** : l'affichage reste, et le port est rouvert tout seul dès qu'il revient. Ce qui est tapé pendant ce temps n'est pas envoyé après coup.
- **Libérer le port** : le rend à un outil de flash sans fermer l'onglet, puis « Reprendre ».
- Changer la vitesse dans la fiche s'applique tout de suite à l'onglet ouvert.
- Journal horodaté, commandes favorites, copier/coller et défilement comme en SSH. Pas de fichiers, de performances ni de diffusion.
- Sous Linux, le compte doit être dans le groupe `dialout`.

**Écran distant VNC** (« Nouvelle session » → « VNC »)
- Affiche et commande l'écran d'une machine qui a un serveur VNC (TigerVNC, x11vnc, serveur intégré à une application Qt…). La connexion est directe, sans passer par SSH.
- **Avec TLS et certificat** (`X509None`, `X509Vnc`, `X509Plain`) : au premier contact, Lucarne montre l'empreinte SHA-256 du certificat et attend ta confirmation. S'il change ensuite, il te prévient. Pour la comparer sur le serveur : `openssl x509 -in cert.pem -noout -fingerprint -sha256`.
- **Avec TLS sans certificat** (`TLSNone`, `TLSVnc`, `TLSPlain`) : la connexion est chiffrée, mais rien ne prouve que c'est bien ta machine qui répond. Lucarne demande ton accord une fois. Si le serveur propose aussi un certificat, c'est lui qui est utilisé.
- **Sans TLS** : possible, mais seulement après ton accord, car l'écran et ce que tu tapes circulent en clair.
- La barre affiche en permanence « TLS », « TLS sans certificat » ou « non chiffré ».
- **Mot de passe** demandé à la connexion, gardé en mémoire seulement. L'utilisateur ne se remplit que si le serveur en demande un.
- **Clic dans l'écran** : le clavier y va (liseré bleu). Clic ailleurs : il revient à Lucarne. Ctrl+Tab, Ctrl+Maj+T / W / L / F et Ctrl + / − / 0 restent à Lucarne.
- **Ctrl+Alt+Suppr** a son bouton, car Windows garde ces touches pour lui.
- **Presse-papiers** : « Envoyer le presse-papiers » donne celui du PC à la machine distante, « Copier » fait l'inverse. Rien n'est échangé tout seul.
- L'image garde ses proportions et s'adapte à la fenêtre. Après une coupure, la dernière image reste affichée et Lucarne se reconnecte. Un onglet caché ne reçoit qu'une image par seconde.

**Bureau à distance RDP** (« Nouvelle session » → « RDP »)
- Ouvre une session sur un PC ou un serveur Windows, ou sur un Linux avec xrdp. Le serveur doit avoir le Bureau à distance activé, ce qui demande une édition Pro, Entreprise ou Serveur de Windows.
- **Utilisateur** : `nom`, `DOMAINE\nom` ou `nom@domaine`. Pour un compte de la machine elle-même : `.\nom`. Le mot de passe est demandé à la connexion et gardé en mémoire seulement. Si le serveur n'exige pas l'authentification NLA, c'est sa propre page de connexion qui s'affiche.
- **Toujours chiffré** : au premier contact, Lucarne montre l'empreinte SHA-256 du certificat, et n'envoie aucun mot de passe avant ta confirmation. S'il change ensuite, il te prévient.
- **L'écran distant prend la taille de l'onglet**, et la suit quand tu redimensionnes la fenêtre : l'image reste nette. Si le serveur ne sait pas changer de taille, l'image est mise à l'échelle.
- Clavier, Ctrl+Alt+Suppr et presse-papiers (texte seulement) : comme en VNC. La disposition du clavier est celle du PC.
- Après une coupure ou un redémarrage de la machine, Lucarne se reconnecte. Si la session a été fermée ou reprise par quelqu'un d'autre, il s'arrête et le dit.

**Dossier .ssh** (icône clé en bas de la barre latérale)
- **Hôtes connus** : la liste de `known_hosts` (machine, type de clé, empreinte), avec recherche et suppression d'une ligne en deux clics. Les noms masqués par OpenSSH (`HashKnownHosts`) se retrouvent en tapant le nom exact, ou `nom:port`.
- **Machines (config)** : ajouter, modifier ou retirer un `Host` de `~/.ssh/config`, avec une aide sous chaque champ, les clés du dossier et les relais proposés, et l'aperçu de ce qui sera écrit. Signale un nom déjà pris, une clé introuvable, un relais inconnu ou un réglage placé plus haut qui l'emporterait.
- Seules les lignes concernées changent : commentaires, options inconnues de Lucarne, `Match` et `Include` restent tels quels. Une nouvelle machine est placée avant les réglages généraux (`Host *`).
- **« Écrire dans ~/.ssh/config »** dans la fiche d'une session : `ssh nom` marche ensuite dans tous les terminaux, VS Code compris.
- Une copie `.bak` (version précédente) est gardée. Si le fichier a changé entre-temps, rien n'est écrit et la saisie est conservée.

**Fichiers : cible en haut, PC en bas (comme WinSCP)**
- **Panneau « Ce PC »** sous les fichiers de la cible. Sa hauteur se règle avec le séparateur et suit la taille de la fenêtre, et un bouton de la barre d'outils le masque ou l'affiche.
- **Glisser-déposer interne** d'un panneau à l'autre, dans les deux sens. Une vignette suit le curseur et la zone d'arrivée s'allume.
- **Double-clic** sur un fichier du PC : il est envoyé dans le dossier courant de la cible. Double-clic sur un fichier de la cible : il est récupéré dans le dossier PC du bas.
- Si un fichier existe déjà, sur le PC **ou sur la cible**, l'appli demande avant de le remplacer.
- **Liste des transferts** : envois, récupérations, synchronisation et ouvertures pour édition s'ajoutent à la suite, sans attendre la fin du précédent. **Trois avancent à la fois**, chacun avec sa progression ; les autres sont « en attente » et partent dans l'ordre.
  - Deux transferts qui touchent au même fichier, ou à un dossier et à son contenu, passent l'un après l'autre.
  - Si l'un est refusé (sudo), il reste dans la liste en attendant ta réponse, et aucun nouveau ne démarre d'ici là. Ceux qui sont en cours continuent.
- **Copier d'une cible à l'autre** : clic droit sur un ou plusieurs fichiers, puis « Envoyer vers *autre onglet* ». Une image compilée sur un serveur arrive ainsi sur la carte reliée au PC, même si les deux machines ne se voient pas. Chaque onglet connecté est proposé, avec son dossier affiché : c'est là que le fichier arrive.
  - Les données traversent le PC en mémoire, **rien n'est écrit sur son disque**. Le reste est celui d'un envoi : MD5 vérifié, droits du fichier remplacé gardés, question avant de remplacer, sudo proposé à l'arrivée, ancien fichier intact après une coupure.
  - L'onglet d'arrivée s'affiche, avec la progression. Fermer l'onglet de départ pendant la copie demande confirmation.
- **Annuler** : la croix d'une ligne arrête ce transfert, ou le retire s'il attendait ; « Tout annuler » vide la liste. L'ancien fichier reste entier tant que le nouveau n'est pas arrivé en totalité, dans les deux sens. Pendant une connexion, « Annuler » l'abandonne.
- **Synchroniser un dossier** (icône dossier avec deux flèches, à droite de « Ce PC ») : compare le dossier ouvert côté PC avec celui ouvert côté cible, sous-dossiers compris, et montre ce qui est nouveau (`+`) ou modifié (`~`). « Envoyer » n'envoie que ces fichiers, vérifiés par MD5.
  - La comparaison porte sur la taille, puis sur le MD5 à taille égale. Sans `md5sum` sur la cible, les fichiers de même taille sont renvoyés.
  - **Rien n'est supprimé sur la cible** : les fichiers qu'elle est seule à avoir restent, et leur nombre est affiché. Ses liens symboliques ne sont pas remplacés.
  - Un fichier modifié **sur la cible** compte aussi comme différent : « Envoyer » le remplace par celui du PC. Regarde la liste avant.
- Un fichier de la cible glissé **hors de la fenêtre** part vers l'explorateur Windows ou le bureau.
- **Dossiers de départ** (cible et PC) réglables dans les options avancées de la fiche. Avec l'option « Reprendre les derniers dossiers utilisés », activée par défaut, chaque session rouvre là où tu t'étais arrêté.
- **Sélection multiple** dans les deux panneaux, comme dans l'Explorateur : Ctrl+clic ajoute ou retire, Maj+clic sélectionne une plage. Une sélection se glisse, s'envoie (« Envoyer (n) » côté PC), se récupère ou se supprime d'un coup. Si des fichiers existent déjà sur le PC, l'appli propose « Tout remplacer », « Garder les miens » ou « Annuler ».
- **Modifier sur le PC** (icône crayon) : le fichier distant s'ouvre dans ton éditeur, et chaque enregistrement est renvoyé tout seul sur la cible, avec vérification MD5. La liste « En édition sur le PC » montre les fichiers suivis ; ✕ arrête le suivi. « non envoyé » : ta dernière modification n'est pas sur la cible (envoi raté, « Plus tard ») ; enregistre de nouveau pour réessayer, et ✕ demande alors un deuxième clic.
  - **Conflit** : avant chaque renvoi, le MD5 du fichier sur la cible est comparé à celui de la version ouverte. Si quelqu'un l'a modifié entre-temps, rien n'est envoyé et l'appli propose « Écraser », « Ouvrir leur version » (récupérée à côté de ta copie, `config.cible.ini`, pour comparer ; ton prochain enregistrement passera sans redemander) ou « Plus tard ».
 L'éditeur se choisit dans ⚙ Préférences (VS Code, Notepad++…). Par défaut, c'est le programme associé, ou le Bloc-notes s'il n'y en a pas.
- Les envois qui **écrasent** un fichier gardent ses droits : un script ou un binaire reste exécutable, un `.conf` en 640 reste en 640. L'écriture passe par une copie `.lucarne-part` renommée à la fin, donc ça marche aussi pour un binaire en cours d'exécution ; quand un fichier est remplacé, sa copie n'est lisible que par toi pendant l'envoi. Connecté en root, le propriétaire du fichier remplacé est gardé aussi. À travers un **lien symbolique**, c'est le fichier désigné qui est remplacé, et le lien reste.
- **Refus de lecture ou d'écriture** (connecté en `admin`, dossier appartenant à `root`) : l'appli explique la cause (« tu es connecté en *admin*, ce dossier appartient à *root* ») et propose « Passer par sudo » pour cette connexion, « Toujours pour cette session » (option enregistrée dans la fiche) ou « Annuler ». L'action refusée est rejouée automatiquement : envoi, récupération, modification sur le PC, nouveau dossier, renommage ou suppression.
  - Pour écrire via sudo, le fichier est envoyé dans un dossier temporaire de `/tmp` (MD5 vérifié), puis déplacé en root vers la bonne destination. S'il remplace un fichier, il garde ses droits et son propriétaire, y compris à l'intérieur d'un dossier envoyé ; sinon, il prend le propriétaire du dossier. Le dossier temporaire est supprimé ensuite.
  - Pour lire via sudo : `sudo cat`.
  - Mot de passe sudo : avec une session à mot de passe, le mot de passe de connexion est essayé d'abord. Sinon, l'appli le demande une fois et le garde en mémoire pour la connexion, jamais sur le disque. Il passe par l'entrée standard de sudo, jamais sur la ligne de commande.
  - La liste des dossiers n'utilise pas sudo.
- Navigation : double-clic, ↑, barre de chemin, ou au **clavier** après un clic dans une liste : ↑ ↓ pour choisir, Entrée pour ouvrir (comme un double-clic : un fichier est donc transféré), Retour arrière pour le dossier parent
- **Filtrer** : le petit champ au-dessus de chaque liste ne garde que les noms qui contiennent le texte, sans tenir compte des majuscules. Entrée ouvre le seul élément trouvé, Échap ou ✕ montre tout. Changer de dossier vide le filtre. Un fichier caché par le filtre n'est jamais sélectionné, donc jamais supprimé ni envoyé avec les autres.
- **Envoi par glisser-déposer** depuis l'explorateur, fichiers et dossiers, avec progression. Les fichiers lâchés ensemble partent en un seul lot.
- **Récupération de dossiers entiers** : glisser un dossier de la cible vers « Ce PC » (ou vers l'Explorateur Windows), bouton Récupérer, clic droit « Récupérer le dossier dans le PC ». L'arborescence est recréée sur le PC, dossiers vides compris. Si le dossier existe déjà sur le PC, l'appli demande avant de fusionner. Les liens symboliques sont ignorés et comptés dans le message de fin, comme les fichiers supprimés de la cible pendant la copie (journaux qui tournent). Sans panneau « Ce PC », l'appli demande le dossier de destination.
- **Dossiers de petits fichiers par `tar`** : à partir de 8 fichiers de moins de 1 Mo en moyenne, un dossier passe en une seule archive `tar` au lieu de trois allers-retours par fichier. À l'envoi, l'archive est extraite dans un dossier temporaire à côté de la destination, vérifiée (nombre de fichiers), puis mise en place : les fichiers remplacés gardent leurs droits, et les MD5 sont comparés. Sans `tar` ou sans la place pour cette copie, Lucarne reprend tout seul fichier par fichier.
- **Transferts en parallèle** : les fichiers d'un dossier, envoyé comme récupéré, ou d'une sélection de plusieurs éléments (« Envoyer (n) »), passent **4 à la fois**, chacun sur son propre canal de la même connexion SSH (5 au plus quand plusieurs transferts avancent ensemble, car un serveur SSH n'accepte que 10 canaux par défaut). Pour beaucoup de petits fichiers, les allers-retours (ouverture du canal, `cat`, `md5sum`) se recouvrent au lieu de s'additionner. Un sous-dossier illisible arrête la récupération avec le diagnostic habituel et la proposition sudo, au lieu de laisser une copie incomplète.
- **Débit affiché** pendant le transfert, à côté du pourcentage : vitesse sur les 3 dernières secondes et temps restant (`45 % · 11.8 Mo/s · reste 12 s`). Le message de fin et l'historique donnent la **vitesse moyenne** (`… · MD5 vérifié ✓ · 10.4 Mo/s`).
- **Vérification MD5** après chaque envoi : le MD5 est calculé pendant l'envoi et comparé à `md5sum` sur la cible. Si la cible n'a pas `md5sum`, l'envoi est signalé « non vérifié ».
- **Noms interdits sous Windows** (`:`, `*`, `?`, `CON`, `aux.txt`, point final…) : à la récupération, le caractère gênant est remplacé par `_` et le message de fin indique combien de noms ont été adaptés. Deux noms qui ne diffèrent que par la casse (`A.txt`, `a.txt`) ne s'écrasent pas : le second devient `a~2.txt`.
- Récupérer, renommer (un nom déjà pris est refusé), nouveau dossier, supprimer (avec confirmation)

- **Clic droit sur un fichier** — côté cible : Récupérer, Envoyer vers un autre onglet, Modifier sur le PC, Renommer (F2), Droits…, Copier le chemin, Supprimer (Suppr). Côté PC : Envoyer vers la cible, Ouvrir, Afficher dans l'explorateur, Copier le chemin.
- **Droits…** : champ en ligne prérempli avec les droits actuels, octal (`755`) ou symbolique (`u+x`, `go-w`), sur un ou plusieurs fichiers. Passe par sudo si besoin, comme le reste.
- **Tri** par nom, taille ou date en cliquant sur l'en-tête (2ᵉ clic : ordre inverse) ; dossiers toujours en tête ; tri mémorisé par panneau. Colonne **Modifié** (masquée si le panneau est étroit).
- **Icônes par type** : source C/C++/Rust/Python, script, config, archive, image, journal, binaire, exécutable (droit `x`).

**Terminal**
- **Recherche** (loupe au-dessus du terminal, ou **Ctrl+Maj+F**) dans tout l'historique affichable, sans tenir compte des majuscules si tu n'en tapes pas. Entrée ou ↑ remonte vers les résultats plus anciens, ↓ redescend. Échap ferme.
- **Clic droit** : menu Copier (sélection) / Coller / Tout effacer (écran + historique). Au clavier : **Ctrl+Maj+C** et **Ctrl+Maj+V**. Un texte de plusieurs lignes collé dans un shell récent attend Entrée au lieu de s'exécuter.
- **Barre de défilement** fine à droite dès qu'il y a de l'historique ; on peut la glisser
- Les noms trop longs (fichiers, sessions, onglets, chemins de l'historique) sont **coupés avec « … »** en gardant la fin et l'extension (`Mission.Imp…x264.mkv`) ; le nom complet s'affiche au survol
- **Journal de session** (bouton ⊙ Journal au-dessus du terminal) : tout ce qui s'affiche est écrit dans un fichier texte, **une ligne = une heure** (`[2026-12-19 00:08:30] diffusion: vm 6821`). Couleurs et séquences d'échappement retirées, retours chariot (barres de progression) gérés. Un dossier par session, un fichier par démarrage : `Documents/Lucarne/journaux/<session>/<date>.log`. Badge **REC** sur l'onglet. Option « Enregistrer automatiquement chaque session » et dossier réglables dans ⚙ Préférences. Une reconnexion est notée dans le journal. Si l'écriture devient impossible (disque plein), le journal s'arrête et l'appli le dit.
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
- **Mise à jour automatique** : au démarrage, Lucarne cherche la dernière version sur GitHub, la télécharge et la met en place sans toucher à la session en cours. Un bandeau propose de redémarrer ; sinon elle sert au prochain démarrage. Un transfert en cours fait demander confirmation. À désactiver dans ⚙ Préférences, où « Mettre à jour maintenant » reste disponible.
  - Le programme garde son nom et son emplacement : un exécutable portable nommé `lucarne-v0.3.0-…` peut donc contenir une version plus récente (voir ⓘ).
  - Si le dossier n'est pas modifiable (paquet `.deb`, dossier système), le bandeau ouvre la page de téléchargement.
  - Il faut un accès à GitHub et `curl` (fourni avec Windows 10 et 11). Derrière un proxy, définir la variable `HTTPS_PROXY`.
- **À propos** (ⓘ) : version, liste des raccourcis, licences, accès aux dossiers de configuration et des journaux. Icône d'application.

**Raccourcis clavier**

| Touche | Action |
|---|---|
| Ctrl+T | Nouvelle session |
| Ctrl+Maj+L | Terminal local (shell du PC) |
| Ctrl+W | Fermer l'onglet |
| Ctrl+Tab / Ctrl+Maj+Tab | Onglet suivant / précédent |
| Ctrl+Maj+C / Ctrl+Maj+V | Copier / coller dans le terminal |
| Ctrl+F | Rechercher une session |
| Ctrl+Maj+F | Rechercher dans le terminal |
| F2 | Renommer (cible seulement) |
| Suppr | Supprimer la sélection (cible seulement, avec confirmation) |
| F5 | Actualiser cible + PC |
| Ctrl+A | Tout sélectionner (dernier panneau cliqué) |
| ↑ / ↓ | Fichier précédent / suivant (dernier panneau cliqué) |
| Entrée | Ouvrir le dossier, ou transférer le fichier, comme un double-clic |
| Retour arrière | Dossier parent |
| Ctrl + / Ctrl − / Ctrl 0 | Taille de l'interface (Ctrl+à en AZERTY) |
| Échap | Fermer ce qui est devant : menu, boîte, fiche (une fiche modifiée reste ouverte) ; sinon vider le filtre |
| Tab / Maj+Tab | Champ suivant / précédent (hors terminal) |

Quand le terminal a le clavier, Ctrl+T, Ctrl+W, Ctrl+F, Ctrl+A, Suppr, Entrée, Retour arrière et les flèches restent au shell (nano, readline…) : utilise alors **Ctrl+Maj+T / W**, qui marchent partout. Pour chercher une session, clique d'abord hors du terminal.

## Sécurité et résilience

**Rien ne se perd**
- Un fichier, envoyé ou récupéré, est écrit à côté de sa destination puis renommé une fois complet (taille vérifiée). Coupure, annulation ou disque plein : l'ancien reste intact.
- `sessions.toml` et `known_hosts` sont remplacés d'un coup. Un `sessions.toml` illisible est mis de côté (`sessions.illisible-….toml`) et signalé, jamais écrasé. Deux fenêtres de Lucarne ouvertes en même temps ne s'effacent pas leurs sessions.
- Fermer la fenêtre ou un onglet demande confirmation si un transfert est en cours ou en attente, ou si une modification n'est pas partie. Une modification enregistrée dans l'éditeur **après** la fermeture n'est pas envoyée.
- Après une coupure, les transferts en cours et en attente sont abandonnés et signalés (ils ne sont pas repris tout seuls). Si l'authentification est refusée pendant une reconnexion, Lucarne attend 3 min entre deux essais pour ne pas faire bloquer le compte.

**La cible n'est pas crue sur parole**
- Les noms et les archives qu'elle envoie ne peuvent pas faire écrire hors du dossier choisi sur le PC.
- « Modifier sur le PC » n'exécute pas les scripts et programmes (`.js`, `.bat`, `.ps1`…) : ils s'ouvrent dans le Bloc-notes, sauf éditeur choisi dans les préférences.
- Dans le terminal, seuls les liens `http(s)` et `mailto` s'ouvrent.
- Clé d'hôte vérifiée à chaque connexion, relais compris.
- VNC : certificat comparé à chaque connexion à celui que tu as accepté. Une fois un certificat retenu, Lucarne ne s'en passe plus sans te le demander. Sans certificat, une écoute du réseau ne donne rien, mais quelqu'un capable de se placer entre ton PC et la machine pourrait se faire passer pour elle : préfère `X509Vnc` hors d'un réseau de confiance. Les images reçues sont contrôlées avant d'être décodées.
- RDP : même vérification du certificat à chaque connexion. L'ancien chiffrement de RDP, trop faible, est refusé.

**Mises à jour**
- Lucarne ne contacte GitHub que pour chercher et télécharger une version : aucune donnée sur toi ou tes cibles n'est envoyée.
- Téléchargement en HTTPS, depuis ce dépôt seulement, et empreinte SHA-256 comparée à celle publiée par GitHub avant de remplacer quoi que ce soit. Un téléchargement raté laisse l'ancien programme en place.
- Il n'y a pas de signature indépendante : la confiance repose sur le compte GitHub du projet.

**Secrets**
- Mots de passe en mémoire seulement, jamais dans un fichier ni sur une ligne de commande.
- Les copies de travail (édition, glisser) sont dans le profil de l'utilisateur, effacées à la fermeture sauf modification non envoyée. Celles qui restent sont effacées à un démarrage suivant, après 30 jours.

## Limites / suite possible

- Le glisser vers l'explorateur utilise la crate `drag` sous Windows (validé) et macOS (jamais testé).
- Les transferts parallèles partagent une seule connexion SSH, donc un seul processus `sshd` côté cible : sur un gros fichier unique, le débit reste limité par le chiffrement sur un cœur de la cible. Plusieurs connexions en parallèle seraient la piste suivante.
- Copie d'une cible à l'autre : fichiers seulement, pas les dossiers. Un fichier que ton compte ne peut pas lire au départ est refusé, sauf si sudo est déjà accepté dans cet onglet. Quand l'arrivée est plus lente que le départ, le terminal de l'onglet de départ répond avec un peu de retard pendant la copie.
- La comparaison d'une synchronisation attend que la liste des transferts soit vide.
- Le suivi du `cd` a besoin de `/proc` sur la cible (Linux, BusyBox compris). Dans un `su` ou un `sudo -s`, le shell appartient à root : son dossier ne peut être lu que s'il est lisible par l'utilisateur de connexion, sinon le panneau ne bouge pas.
- Un seul relais par session (pas de chaîne de rebonds).
- Tunnels : TCP du PC vers la cible seulement (pas de `-R` ni de `-D`).
- Synchronisation : du PC vers la cible seulement, sans liste d'exclusions. Des fichiers créés côté cible entre la comparaison et l'envoi ne sont pas revus.
- VNC : le TLS sans certificat demande un serveur qui accepte TLS 1.2 (c'est le cas de TigerVNC). Pas de son, de transfert de fichiers ni de changement de taille de l'écran distant depuis Lucarne.
- VNC : le protocole ne tient compte que des 8 premiers caractères du mot de passe (sauf `X509Plain`), et le presse-papiers se limite aux caractères d'Europe de l'Ouest.
- RDP : testé avec un serveur simulé, **pas encore avec un vrai Windows ni xrdp**. Pas de son, d'imprimante, de disque partagé ni de copie de fichiers. Le curseur reste une flèche, et la touche Pause n'est pas transmise.
- RDP : connexion par NTLM seulement. Un domaine qui impose Kerberos, un compte Microsoft Entra ou une ferme de serveurs ne marchent pas.
- RDP : sous Linux, la disposition du clavier est déduite de la langue du système (`LANG`).
- Port série : testé avec un port simulé, **pas encore avec une vraie carte**. Pas de transfert de fichiers (XMODEM…), pas d'écho local, et un long collage part sans pause entre les lignes : sans contrôle de flux, une cible lente (U-Boot) peut en perdre une partie.
