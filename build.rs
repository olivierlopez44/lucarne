// Icône et informations de version intégrées à lucarne.exe (visibles dans
// l'Explorateur, la barre des tâches et les raccourcis de l'installeur).
// On teste l'OS *cible* et non l'hôte : la CI GitLab compile l'exe Windows
// depuis Linux (MinGW, windres).
fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/icon.ico");
        res.set("ProductName", "Lucarne");
        res.set("FileDescription", "Lucarne");
        res.compile().expect("ressource Windows (icône) : échec de compilation");
    }
}
