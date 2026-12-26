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
    manual();
}

/// Liste des fichiers du manuel à embarquer (`src/local.rs`).
fn manual() {
    let root = std::path::Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("docs/manuel");
    println!("cargo:rerun-if-changed=docs/manuel");
    let mut list = String::from("const MANUAL: &[(&str, &[u8])] = &[\n");
    for sub in ["", "films/"] {
        for file in std::fs::read_dir(root.join(sub)).unwrap().map(|f| f.unwrap()).filter(|f| f.path().is_file()) {
            list += &format!("({:?}, include_bytes!({:?})),\n", format!("{sub}{}", file.file_name().to_str().unwrap()), file.path());
        }
    }
    std::fs::write(std::path::Path::new(&std::env::var("OUT_DIR").unwrap()).join("manuel.rs"), list + "];").unwrap();
}
