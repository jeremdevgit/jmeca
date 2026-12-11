fn main() {
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(
        tauri_build::AppManifest::new().commands(&[
            "load_vault",
            "save_vault",
            "export_vault",
            "import_vault",
            "export_attachment",
            "print_report",
            "search_stations",
            "update_install_kind",
        ]),
    ))
    .expect("échec de la configuration Tauri");
}
