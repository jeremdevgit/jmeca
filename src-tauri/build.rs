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
            "obd_list_serial",
            "obd_scan_ble",
            "obd_read",
            "obd_clear",
            "ai_status",
            "ai_install",
            "ai_cancel_install",
            "ai_remove",
            "ai_ask",
            "ai_cancel_ask",
            "update_install_kind",
            "update_prepare",
        ]),
    ))
    .expect("échec de la configuration Tauri");
}
