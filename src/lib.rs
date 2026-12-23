//! Cœur de Lucarne, sans interface : connexion SSH, fichiers de la
//! cible, fichiers du PC et sessions. Séparé de l'interface pour pouvoir
//! être testé (`cargo test`) et réutilisé (exemple `selftest`).

pub mod history;
pub mod local;
pub mod log;
pub mod monitor;
pub mod rate;
pub mod rdp;
pub mod remote;
pub mod serial;
pub mod session;
pub mod snippets;
pub mod sshconfig;
pub mod sshedit;
pub mod update;
pub mod vnc;
