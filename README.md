<div align="center">

<img src="assets/icon.png" width="96" alt="">

# Lucarne

**Terminal SSH et explorateur de fichiers pour cibles embarquées, même sans SFTP.**

[![CI](https://github.com/olivierlopez44/lucarne/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/olivierlopez44/lucarne/actions/workflows/ci.yml)
[![Version](https://img.shields.io/github/v/release/olivierlopez44/lucarne?label=version)](https://github.com/olivierlopez44/lucarne/releases/latest)
![Windows et Linux](https://img.shields.io/badge/Windows%20%7C%20Linux-informational)

[Télécharger](https://github.com/olivierlopez44/lucarne/releases/latest) · [Guide complet](docs/guide.md) · [Développement](docs/developpement.md)

<picture>
  <source media="(prefers-color-scheme: light)" srcset="docs/captures/principal-clair.png">
  <img src="docs/captures/principal-sombre.png" alt="Fenêtre de Lucarne : sessions à gauche, fichiers de la cible et du PC au centre, terminal SSH à droite">
</picture>

</div>

## Pourquoi Lucarne ?

Beaucoup de cartes embarquées n'ont qu'un serveur SSH minimal et BusyBox : pas de SFTP, pas de scp. Les explorateurs de fichiers habituels ne peuvent alors pas s'y connecter.

Lucarne n'a besoin que de **SSH et d'un shell**. Terminal et fichiers partagent la même connexion, et il n'y a rien à installer sur la cible.

## Fonctions

- **Fichiers par glisser-déposer** entre le PC et la cible, dossiers entiers compris. Chaque envoi est vérifié par MD5 quand la cible a `md5sum`.
- **Modifier sur le PC** : le fichier distant s'ouvre dans ton éditeur et repart sur la cible à chaque enregistrement. Si quelqu'un l'a changé entre-temps, Lucarne te prévient.
- **Reconnexion automatique** après un redémarrage, un câble débranché ou un flash.
- **sudo proposé au bon moment**, quand un dossier appartient à root.
- **Performances de la cible** : processeur, mémoire, disques, réseau, températures et processus.
- **Diffusion** : une commande tapée une fois part sur plusieurs cibles.
- **Commandes favorites** : un bouton, une touche ou une abréviation, avec confirmation pour celles qui arrêtent ou effacent.
- **Relais SSH** (`ProxyJump`), import de `~/.ssh/config` et installation d'une clé en un clic.
- **Terminal local**, journal de session horodaté, thèmes clair et sombre.

**Nouveau dans la 0.3.0** :

- **Console sur port série** (U-Boot, démarrage). Testée avec un port simulé, pas encore avec une vraie carte.
- **Gestion du dossier `.ssh`** : hôtes connus et machines du fichier `config`.
- **Mise à jour automatique** au démarrage, désactivable. Les versions 0.1.0 et 0.2.0 se remplacent à la main une dernière fois.

**Nouveau dans la 0.4.0** :

- **Synchroniser un dossier** du PC vers la cible : Lucarne montre ce qui a changé et n'envoie que ça. Rien n'est supprimé sur la cible.
- **Tunnels SSH** : l'interface web d'une carte s'ouvre sur `localhost`, et revient après une coupure.
- **Recherche dans le terminal** (Ctrl+Maj+F).

**Nouveau dans la 0.5.0** :

- **Écran distant VNC**, avec mot de passe, et chiffré par TLS si le serveur le permet. Le certificat est vérifié à chaque connexion ; le TLS sans certificat de TigerVNC (`TLSVnc`) marche aussi, après ton accord.

**Nouveau dans la 0.6.0** :

- **Bureau à distance RDP** (Windows, xrdp) dans un onglet, à la taille exacte de la fenêtre. Toujours chiffré, certificat vérifié à chaque connexion. Testé avec un serveur simulé, pas encore avec un vrai Windows.

**Nouveau dans la 0.6.1** : que des corrections, après une relecture complète du code.

- **Transferts** : droits et propriétaire gardés partout, un fichier disparu ou un lot interrompu n'est plus passé sous silence, `README` et `readme` ne s'écrasent plus sous Windows.
- **Connexion** : un gros collage ne bloque plus le terminal, « Annuler » abandonne vraiment, les serveurs qui demandent le mot de passe par une question sont acceptés.
- **Fenêtre** : une fiche commencée ou un transfert en attente demande confirmation avant de fermer.

**Nouveau dans la 0.7.0** :

- **Liste des transferts** : trois avancent en même temps, les autres attendent leur tour. Chacun s'annule séparément.
- **Fichiers** : un filtre au-dessus de chaque liste, et la navigation au clavier (flèches, Entrée, Retour arrière).
- **Sessions** : un bouton rouvre celles de la dernière fois, et une commande peut être lancée à chaque connexion.
- **Historique** : les transferts annulés ou coupés y figurent aussi.

**Nouveau dans la 0.8.0** :

- **Manuel animé** : l'icône livre, en bas à gauche, ouvre un manuel qui montre chaque geste sur la vraie interface. Il marche sans Internet.

**Nouveau dans la 0.9.0** :

- **Copier d'une cible à l'autre** : clic droit sur un fichier, « Envoyer vers » un autre onglet. Une image compilée sur un serveur va droit sur la carte, vérifiée par MD5, sans copie sur le PC.

**Nouveau dans la 0.10.0** :

- **Nouveau logo**, et un écran d'accueil : tes sessions récentes et tes favoris en cartes, un clic connecte.
- **Fiche de session plus courte** : les options avancées sont repliées et résumées, « Enregistrer » reste toujours visible.
- **Plus de place pour le terminal** : commandes favorites, recherche et journal sur une seule ligne. « Envoyer… » et « Récupérer » sont écrits en toutes lettres.

Le [guide](docs/guide.md) décrit chaque fonction, les raccourcis clavier et les limites connues.

## En images

| Performances de la cible | Diffusion vers plusieurs cibles |
|:---:|:---:|
| [![Vue détaillée : processeur, mémoire, disques, réseau et processus](docs/captures/performances.png)](docs/captures/performances.png) | [![Une commande envoyée à trois cibles à la fois](docs/captures/diffusion.png)](docs/captures/diffusion.png) |
| **Commandes favorites** | **Thème clair** |
| [![Fiche d'une commande favorite, avec abréviation et raccourci](docs/captures/commandes.png)](docs/captures/commandes.png) | [![La fenêtre principale en thème clair](docs/captures/principal-clair.png)](docs/captures/principal-clair.png) |

<sub>Captures de l'interface avec des données de démonstration.</sub>

## Installation

Les fichiers sont sur la [page de la dernière version](https://github.com/olivierlopez44/lucarne/releases/latest).

| Système | Fichier |
|---|---|
| Windows, installeur (sans droits admin) | `lucarne_<version>_x64-setup.exe` |
| Windows, sans installation | `lucarne-v<version>-windows-portable.exe` |
| Debian, Ubuntu | `lucarne_<version>_amd64.deb` |
| Autres Linux | `lucarne_<version>_x86_64.AppImage` |

Le paquet `.deb` ne se met pas à jour tout seul : Lucarne signale la nouvelle version et ouvre la page de téléchargement.

Les exécutables Windows ne sont pas signés : SmartScreen peut afficher un avertissement au premier lancement.

L'interface est en français uniquement.

### Compiler soi-même

Avec [Rust](https://rustup.rs) stable :

```sh
git clone https://github.com/olivierlopez44/lucarne.git
cd lucarne
cargo run --release
```

Sous Linux, il faut d'abord quelques [paquets de développement](docs/developpement.md#compiler).

## Sécurité

- Les mots de passe restent **en mémoire** : jamais dans un fichier, jamais sur une ligne de commande.
- La **clé d'hôte** est vérifiée à chaque connexion, relais compris.
- Un fichier n'est remplacé qu'une fois le nouveau **arrivé en entier**. Après une coupure, l'ancien est intact.
- Les noms et archives envoyés par la cible ne peuvent pas faire écrire hors du dossier choisi.

Détails dans le [guide](docs/guide.md#sécurité-et-résilience).

## Licence

Lucarne est sous [licence MIT](LICENSE).

L'application est écrite en Rust avec [iced](https://github.com/iced-rs/iced), [russh](https://github.com/Eugeny/russh), [IronRDP](https://github.com/Devolutions/IronRDP) et une [version modifiée](docs/developpement.md#dépendance-modifiée) d'[iced_term](https://github.com/Harzu/iced_term) (MIT), qui s'appuie sur le moteur d'Alacritty.

Polices intégrées : Inter et JetBrains Mono (OFL), Lucide (ISC). Leurs licences sont dans [assets/fonts](assets/fonts).
