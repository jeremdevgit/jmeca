//! Optional local AI assistant: pinned model + pinned llama.cpp `llama-server`, downloaded on demand,
//! verified by SHA-256, run on 127.0.0.1 with a random port and API key, stopped with the app.
use futures::StreamExt;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
    time::Duration,
};
use tauri::{ipc::Channel, Manager, State};

// Model: khazarai/Qwen3.5-4B-Car-Diagnostics, GGUF quantisation by mradermacher (Apache-2.0), pinned commit.
pub const MODEL_URL: &str = "https://huggingface.co/mradermacher/Qwen3.5-4B-Car-Diagnostics-GGUF/resolve/bb4eab691eb54530d05457755803fd0153adbe06/Qwen3.5-4B-Car-Diagnostics.Q4_K_M.gguf";
pub const MODEL_SHA256: &str = "7e8b7b283d6855ad537ed52dfef8a624102f802131a0c36e4105d66e117bfc31";
pub const MODEL_SIZE: u64 = 2_783_448_128;
const ENGINE_TAG: &str = "b13132";

pub struct Engine {
    pub file: &'static str,
    pub sha256: &'static str,
    pub size: u64,
    /// SHA-256 of the canonical listing (`path<TAB>sha256` per line) of the extracted engine folder.
    pub tree_sha256: &'static str,
}
/// llama.cpp release b13132 (source contains LLM_ARCH_QWEN35), CPU builds (Metal on macOS arm64).
pub fn engine_for(os: &str, arch: &str) -> Option<Engine> {
    Some(match (os, arch) {
        ("macos", "aarch64") => Engine {
            file: "llama-b13132-bin-macos-arm64.tar.gz",
            sha256: "32af61fb235f2cced4a291977c425926884e6f2dc59bdd72017fa8285cabe7db",
            size: 17_266_103,
            tree_sha256: "f8219ac30e185c5bba7e1bffa44cc531d9fa937abfba68ffc16bb1d9f8979ad8",
        },
        ("macos", "x86_64") => Engine {
            file: "llama-b13132-bin-macos-x64.tar.gz",
            sha256: "74bfdbd08e8443ed6773c5027c9b2b9b71a5c557da68e95fffae665fa7d7cc34",
            size: 12_840_545,
            tree_sha256: "80d29f712857a0970ad01a1088dbf883fd6a08d4757425f52965b20cd70d99c8",
        },
        ("windows", "x86_64") => Engine {
            file: "llama-b13132-bin-win-cpu-x64.zip",
            sha256: "a6e7c6fc3473e09dd2af53cb6a1ee5db97278afa27e8e423d88098e698819938",
            size: 25_646_806,
            tree_sha256: "1e359d8e976ac22313396cba9da92ca79a4018d323496cdb3cfcb87554d00e88",
        },
        ("windows", "aarch64") => Engine {
            file: "llama-b13132-bin-win-cpu-arm64.zip",
            sha256: "e85df35da88f54d442ac70f3189ed18a815c6b8f12c609590139e5003e5dfee0",
            size: 13_661_978,
            tree_sha256: "698599239745faa4275e2b0d606df2cce7d65d06a362cae328419959f395adab",
        },
        ("linux", "x86_64") => Engine {
            file: "llama-b13132-bin-ubuntu-x64.tar.gz",
            sha256: "881768c96a88784bfd9e90e68855612ab3929a03c2e58c80b5492fa396588529",
            size: 23_861_853,
            tree_sha256: "28521d58fa479e14ecf4a97a7346d60cf75a79fba90ebff4da7318eeb58bcea0",
        },
        ("linux", "aarch64") => Engine {
            file: "llama-b13132-bin-ubuntu-arm64.tar.gz",
            sha256: "105f9a985ce132f829be58218726fa32b23a5ab438953769ae76ba25cec7bd1c",
            size: 19_395_987,
            tree_sha256: "25198be7a56d85b3afde759d0765750694f55adb8979eddd3edec3094205617b",
        },
        _ => return None,
    })
}
fn engine_url(e: &Engine) -> String {
    format!(
        "https://github.com/ggml-org/llama.cpp/releases/download/{ENGINE_TAG}/{}",
        e.file
    )
}

#[derive(Default)]
pub struct AiState {
    child: Mutex<Option<Child>>,
    server: Mutex<Option<(u16, String)>>,
    cancel: AtomicBool,
    installing: AtomicBool,
    /// (id of the current question, cancelled?). A stale window cannot cancel a newer question.
    ask: Mutex<(String, bool)>,
    /// Serialises engine start-up so two questions never kill each other's server.
    start: tokio::sync::Mutex<()>,
}
impl AiState {
    pub fn stop(&self) {
        if let Some(mut c) = self.child.lock().ok().and_then(|mut g| g.take()) {
            let _ = c.kill();
            let _ = c.wait();
        }
        if let Ok(mut s) = self.server.lock() {
            *s = None;
        }
    }
}

#[derive(Serialize, Clone)]
#[serde(tag = "event", rename_all = "lowercase")]
pub enum AiEvent {
    Progress {
        phase: &'static str,
        done: u64,
        total: u64,
    },
    Done,
}

/// Redirections may only lead to the hosts that legitimately serve these files, over https.
pub fn redirect_allowed(url: &reqwest::Url) -> bool {
    let host = url.host_str().unwrap_or("");
    if cfg!(test) && host == "127.0.0.1" {
        return true;
    }
    if url.scheme() != "https" {
        return false;
    }
    let under = |d: &str| host == d || host.ends_with(&format!(".{d}"));
    [
        "github.com",
        "githubusercontent.com",
        "huggingface.co",
        "hf.co",
    ]
    .iter()
    .any(|d| under(d))
}

pub fn sha256_file(path: &Path) -> Result<String, String> {
    let mut f = fs::File::open(path).map_err(|_| "Lecture du fichier impossible.")?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f
            .read(&mut buf)
            .map_err(|_| "Lecture du fichier impossible.")?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(hex::encode(h.finalize()))
}

/// Free space check: needed bytes plus a safety margin.
pub fn enough_space(dir: &Path, needed: u64) -> Result<(), String> {
    let free = fs4::available_space(dir).map_err(|_| "Espace disque indisponible.")?;
    if free < needed + 300 * 1024 * 1024 {
        return Err(format!(
            "Espace disque insuffisant : {} Mo nécessaires, {} Mo libres.",
            (needed + 300 * 1024 * 1024) / 1_048_576,
            free / 1_048_576
        ));
    }
    Ok(())
}

/// Downloads `url` to `dest` (resuming `dest.part`), verifies size and SHA-256, then renames.
pub async fn download_verified(
    url: &str,
    dest: &Path,
    sha: &str,
    size: u64,
    phase: &'static str,
    cancel: &AtomicBool,
    emit: &(dyn Fn(AiEvent) + Sync),
) -> Result<(), String> {
    if dest.exists() && sha256_file(dest).map(|h| h == sha).unwrap_or(false) {
        return Ok(());
    }
    let part = dest.with_extension("part");
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(20))
        .read_timeout(Duration::from_secs(60))
        .redirect(reqwest::redirect::Policy::custom(|a| {
            if a.previous().len() > 5 || !redirect_allowed(a.url()) {
                a.stop()
            } else {
                a.follow()
            }
        }))
        .build()
        .map_err(|_| "Réseau indisponible.")?;
    let mut have = fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
    if have > size {
        let _ = fs::remove_file(&part);
        have = 0;
    }
    if have < size {
        let mut req = client.get(url);
        if have > 0 {
            req = req.header("Range", format!("bytes={have}-"));
        }
        let resp = req
            .send()
            .await
            .map_err(|_| "Téléchargement impossible. Vérifiez votre connexion.")?;
        let status = resp.status();
        let mut file = if status.as_u16() == 206 && have > 0 {
            fs::OpenOptions::new().append(true).open(&part)
        } else if status.is_success() {
            have = 0;
            fs::File::create(&part)
        } else {
            return Err(format!("Le serveur a refusé le téléchargement ({status})."));
        }
        .map_err(|_| "Écriture impossible.")?;
        let mut stream = resp.bytes_stream();
        let mut last = std::time::Instant::now();
        while let Some(chunk) = stream.next().await {
            if cancel.load(Ordering::SeqCst) {
                return Err("Téléchargement annulé.".into());
            }
            let chunk =
                chunk.map_err(|_| "Téléchargement interrompu : relancez pour reprendre.")?;
            have += chunk.len() as u64;
            if have > size {
                let _ = fs::remove_file(&part);
                return Err("Fichier plus volumineux que prévu.".into());
            }
            file.write_all(&chunk)
                .map_err(|_| "Écriture impossible. Vérifiez l'espace disque.")?;
            if last.elapsed() > Duration::from_millis(250) {
                emit(AiEvent::Progress {
                    phase,
                    done: have,
                    total: size,
                });
                last = std::time::Instant::now();
            }
        }
        file.sync_all().map_err(|_| "Écriture impossible.")?;
    }
    emit(AiEvent::Progress {
        phase: "verify",
        done: size,
        total: size,
    });
    let size_ok = fs::metadata(&part)
        .map(|m| m.len() == size)
        .unwrap_or(false);
    if !size_ok || sha256_file(&part)? != sha {
        let _ = fs::remove_file(&part);
        return Err(
            "Empreinte SHA-256 incorrecte : le fichier a été supprimé, relancez le téléchargement."
                .into(),
        );
    }
    fs::rename(&part, dest).map_err(|_| "Enregistrement impossible.")?;
    Ok(())
}

fn safe_rel(p: &Path) -> bool {
    p.components()
        .all(|c| matches!(c, std::path::Component::Normal(_)))
}
/// Extracts an engine archive flattening the single top folder; rejects traversal and unsafe links.
pub fn extract_engine(archive: &Path, dest: &Path) -> Result<(), String> {
    fs::create_dir_all(dest).map_err(|_| "Dossier impossible à créer.")?;
    let name = archive.to_string_lossy().to_string();
    let strip = |p: &Path| -> Option<PathBuf> {
        let mut it = p.components();
        let first = it.next()?;
        // zip archives are flat; tar archives have one top folder.
        if name.ends_with(".zip") {
            Some(p.to_path_buf())
        } else {
            let _ = first;
            let rest: PathBuf = it.collect();
            if rest.as_os_str().is_empty() {
                None
            } else {
                Some(rest)
            }
        }
    };
    if name.ends_with(".zip") {
        let mut z =
            zip::ZipArchive::new(fs::File::open(archive).map_err(|_| "Archive illisible.")?)
                .map_err(|_| "Archive invalide.")?;
        for i in 0..z.len() {
            let mut f = z.by_index(i).map_err(|_| "Archive invalide.")?;
            let rel = f
                .enclosed_name()
                .ok_or("Chemin dangereux dans l'archive.")?;
            let Some(rel) = strip(&rel) else { continue };
            if !safe_rel(&rel) {
                return Err("Chemin dangereux dans l'archive.".into());
            }
            let out = dest.join(&rel);
            if f.is_dir() {
                fs::create_dir_all(&out).map_err(|_| "Extraction impossible.")?;
            } else {
                if let Some(p) = out.parent() {
                    fs::create_dir_all(p).map_err(|_| "Extraction impossible.")?;
                }
                let mut o = fs::File::create(&out).map_err(|_| "Extraction impossible.")?;
                std::io::copy(&mut f, &mut o).map_err(|_| "Extraction impossible.")?;
            }
        }
    } else {
        let gz = flate2::read::GzDecoder::new(
            fs::File::open(archive).map_err(|_| "Archive illisible.")?,
        );
        let mut tar = tar::Archive::new(gz);
        for entry in tar.entries().map_err(|_| "Archive invalide.")? {
            let mut e = entry.map_err(|_| "Archive invalide.")?;
            let path = e.path().map_err(|_| "Archive invalide.")?.into_owned();
            let Some(rel) = strip(&path) else { continue };
            if !safe_rel(&rel) {
                return Err("Chemin dangereux dans l'archive.".into());
            }
            let kind = e.header().entry_type();
            if kind.is_symlink() || kind.is_hard_link() {
                let target = e
                    .link_name()
                    .map_err(|_| "Archive invalide.")?
                    .ok_or("Lien invalide.")?;
                if !safe_rel(&target) {
                    return Err("Lien dangereux dans l'archive.".into());
                }
            } else if !(kind.is_file() || kind.is_dir()) {
                continue;
            }
            let out = dest.join(&rel);
            if let Some(p) = out.parent() {
                fs::create_dir_all(p).map_err(|_| "Extraction impossible.")?;
            }
            e.unpack(&out).map_err(|_| "Extraction impossible.")?;
        }
    }
    Ok(())
}

/// Hash of every file of the engine folder (symlinks are recorded by target), relative paths with '/'.
pub fn hash_tree(root: &Path) -> Result<std::collections::BTreeMap<String, String>, String> {
    fn walk(
        dir: &Path,
        root: &Path,
        out: &mut std::collections::BTreeMap<String, String>,
    ) -> Result<(), String> {
        for e in fs::read_dir(dir).map_err(|_| "Lecture du dossier impossible.")? {
            let e = e.map_err(|_| "Lecture du dossier impossible.")?;
            let path = e.path();
            let rel = path
                .strip_prefix(root)
                .map_err(|_| "Chemin invalide.")?
                .to_string_lossy()
                .replace('\\', "/");
            let meta = fs::symlink_metadata(&path).map_err(|_| "Lecture du fichier impossible.")?;
            if meta.file_type().is_symlink() {
                let t = fs::read_link(&path).map_err(|_| "Lien illisible.")?;
                out.insert(rel, format!("link:{}", t.to_string_lossy()));
            } else if meta.is_dir() {
                walk(&path, root, out)?;
            } else {
                out.insert(rel, sha256_file(&path)?);
            }
        }
        Ok(())
    }
    let mut out = std::collections::BTreeMap::new();
    walk(root, root, &mut out)?;
    Ok(out)
}
/// Canonical digest of a file listing: pinned per platform in `Engine::tree_sha256`.
pub fn tree_digest(files: &std::collections::BTreeMap<String, String>) -> String {
    let mut h = Sha256::new();
    for (k, v) in files {
        h.update(format!("{k}\t{v}\n").as_bytes());
    }
    hex::encode(h.finalize())
}
pub fn write_manifest(dir: &Path) -> Result<(), String> {
    let m = serde_json::json!({"tag": ENGINE_TAG, "model_size": MODEL_SIZE, "files": hash_tree(&dir.join("engine"))?});
    fs::write(dir.join("installed.ok"), m.to_string())
        .map_err(|_| "Écriture impossible.".to_string())
}
/// Re-checks the engine files (SHA-256 recorded at install time), the engine version and the model size.
pub fn verify_install(dir: &Path, pinned_tree: &str) -> Result<(), String> {
    let bad = || "Installation de l'assistant altérée : réinstallez-le.".to_string();
    let m: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(dir.join("installed.ok")).map_err(|_| "Assistant non installé.")?,
    )
    .map_err(|_| bad())?;
    if m["tag"] != ENGINE_TAG || m["model_size"] != MODEL_SIZE {
        return Err(bad());
    }
    if fs::metadata(dir.join("model.gguf"))
        .map(|x| x.len())
        .unwrap_or(0)
        != MODEL_SIZE
    {
        return Err(bad());
    }
    let now = hash_tree(&dir.join("engine"))?;
    let want: std::collections::BTreeMap<String, String> =
        serde_json::from_value(m["files"].clone()).map_err(|_| bad())?;
    // The pinned digest lives in the code: rewriting installed.ok is not enough to run other files.
    if now != want
        || tree_digest(&now) != pinned_tree
        || !now.keys().any(|k| k.starts_with("llama-server"))
    {
        return Err(bad());
    }
    Ok(())
}
fn ai_dir(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    let d = app
        .path()
        .app_data_dir()
        .map_err(|_| "Dossier de données inaccessible.")?
        .join("ai");
    fs::create_dir_all(&d).map_err(|_| "Impossible de créer le dossier.")?;
    Ok(d)
}
fn server_bin(dir: &Path) -> PathBuf {
    dir.join("engine").join(if cfg!(windows) {
        "llama-server.exe"
    } else {
        "llama-server"
    })
}

#[derive(Serialize)]
pub struct AiStatus {
    installed: bool,
    running: bool,
    supported: bool,
    model_size: u64,
    engine_size: u64,
    installing: bool,
}
#[tauri::command]
pub fn ai_status(app: tauri::AppHandle, st: State<AiState>) -> Result<AiStatus, String> {
    let eng = engine_for(std::env::consts::OS, std::env::consts::ARCH);
    let dir = ai_dir(&app)?;
    Ok(AiStatus {
        installed: dir.join("model.gguf").exists()
            && server_bin(&dir).exists()
            && dir.join("installed.ok").exists(),
        running: st.server.lock().map(|s| s.is_some()).unwrap_or(false),
        supported: eng.is_some(),
        model_size: MODEL_SIZE,
        engine_size: eng.map(|e| e.size).unwrap_or(0),
        installing: st.installing.load(Ordering::SeqCst),
    })
}
#[tauri::command]
pub fn ai_cancel_install(st: State<AiState>) {
    st.cancel.store(true, Ordering::SeqCst);
}
#[tauri::command]
pub async fn ai_install(
    app: tauri::AppHandle,
    st: State<'_, AiState>,
    on_event: Channel<AiEvent>,
) -> Result<(), String> {
    let eng = engine_for(std::env::consts::OS, std::env::consts::ARCH)
        .ok_or("Plateforme non prise en charge par l'assistant.")?;
    if st.installing.swap(true, Ordering::SeqCst) {
        return Err("Installation déjà en cours.".into());
    }
    st.cancel.store(false, Ordering::SeqCst);
    let result = async {
        let dir = ai_dir(&app)?;
        // An install in progress is never "installed": drop the marker and any running engine first.
        st.stop();
        let _ = fs::remove_file(dir.join("installed.ok"));
        let have = fs::metadata(dir.join("model.gguf").with_extension("part"))
            .map(|m| m.len())
            .unwrap_or(0);
        enough_space(&dir, (MODEL_SIZE.saturating_sub(have)) + eng.size * 3)?;
        let emit = |e: AiEvent| {
            let _ = on_event.send(e);
        };
        download_verified(
            MODEL_URL,
            &dir.join("model.gguf"),
            MODEL_SHA256,
            MODEL_SIZE,
            "model",
            &st.cancel,
            &emit,
        )
        .await?;
        let archive = dir.join(eng.file);
        download_verified(
            &engine_url(&eng),
            &archive,
            eng.sha256,
            eng.size,
            "engine",
            &st.cancel,
            &emit,
        )
        .await?;
        let engine_dir = dir.join("engine");
        let _ = fs::remove_dir_all(&engine_dir);
        extract_engine(&archive, &engine_dir)?;
        let _ = fs::remove_file(&archive);
        if !server_bin(&dir).exists() {
            return Err("llama-server absent de l'archive.".to_string());
        }
        let digest = tree_digest(&hash_tree(&engine_dir)?);
        if digest != eng.tree_sha256 {
            let _ = fs::remove_dir_all(&engine_dir);
            return Err("Archive du moteur inattendue.".to_string());
        }
        write_manifest(&dir)?;
        emit(AiEvent::Done);
        Ok(())
    }
    .await;
    st.installing.store(false, Ordering::SeqCst);
    result
}
#[tauri::command]
pub fn ai_remove(app: tauri::AppHandle, st: State<AiState>) -> Result<(), String> {
    if st.installing.load(Ordering::SeqCst) {
        return Err("Installation en cours.".into());
    }
    st.stop();
    let dir = ai_dir(&app)?;
    fs::remove_dir_all(&dir)
        .map_err(|_| "Suppression impossible : fermez les fichiers ouverts.")?;
    Ok(())
}

/// If JMeca crashes or is killed, the engine must not survive it (orphan holding 3+ GB of memory).
#[cfg(windows)]
fn tie_to_app_lifetime(child: &Child) {
    use std::os::windows::io::AsRawHandle;
    use std::sync::OnceLock;
    use windows_sys::Win32::System::JobObjects::*;
    static JOB: OnceLock<usize> = OnceLock::new();
    let job = *JOB.get_or_init(|| unsafe {
        let h = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if h.is_null() {
            return 0;
        }
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        SetInformationJobObject(
            h,
            JobObjectExtendedLimitInformation,
            &info as *const _ as *const core::ffi::c_void,
            std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        );
        // The handle stays open until the process dies; Windows then closes it and kills the job.
        h as usize
    });
    if job != 0 {
        unsafe {
            AssignProcessToJobObject(job as *mut core::ffi::c_void, child.as_raw_handle());
        }
    }
}
/// Unix: a tiny watchdog shell kills the engine as soon as this process is gone.
#[cfg(unix)]
fn tie_to_app_lifetime(child: &Child) {
    spawn_watchdog(std::process::id(), child.id());
}
#[cfg(unix)]
pub fn spawn_watchdog(parent: u32, child: u32) {
    let w = Command::new("/bin/sh")
        .args([
            "-c",
            r#"while kill -0 "$1" 2>/dev/null && kill -0 "$2" 2>/dev/null; do sleep 1; done; kill -0 "$1" 2>/dev/null || kill "$2" 2>/dev/null"#,
            "sh",
            &parent.to_string(),
            &child.to_string(),
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    // Reap the watchdog when it ends (no zombie).
    if let Ok(mut w) = w {
        std::thread::spawn(move || {
            let _ = w.wait();
        });
    }
}
fn free_port() -> Result<u16, String> {
    let l = std::net::TcpListener::bind("127.0.0.1:0").map_err(|_| "Aucun port libre.")?;
    Ok(l.local_addr().map_err(|_| "Aucun port libre.")?.port())
}
pub fn random_key() -> String {
    format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    )
}
/// The API key is passed through the LLAMA_API_KEY environment variable (not visible in the process list).
pub fn server_args(model: &Path, port: u16) -> Vec<String> {
    [
        "-m",
        &model.to_string_lossy(),
        "--host",
        "127.0.0.1",
        "--port",
        &port.to_string(),
        "-c",
        "8192",
        "--no-webui",
        "--jinja",
        "--no-slots",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect()
}
async fn ensure_running(app: &tauri::AppHandle, st: &AiState) -> Result<(u16, String), String> {
    let _start = st.start.lock().await;
    if let Some(s) = st.server.lock().map_err(|_| "Assistant occupé.")?.clone() {
        let alive = st
            .child
            .lock()
            .map(|mut c| {
                c.as_mut()
                    .map(|c| c.try_wait().ok().flatten().is_none())
                    .unwrap_or(false)
            })
            .unwrap_or(false);
        if alive {
            return Ok(s);
        }
    }
    st.stop();
    let dir = ai_dir(app)?;
    if !dir.join("installed.ok").exists() {
        return Err("Assistant non installé.".into());
    }
    {
        let d = dir.clone();
        let pinned = engine_for(std::env::consts::OS, std::env::consts::ARCH)
            .ok_or("Plateforme non prise en charge par l'assistant.")?
            .tree_sha256;
        tauri::async_runtime::spawn_blocking(move || verify_install(&d, pinned))
            .await
            .map_err(|_| "Assistant occupé.")??;
    }
    let (port, key) = (free_port()?, random_key());
    let mut cmd = Command::new(server_bin(&dir));
    cmd.env_clear()
        .env("LLAMA_API_KEY", &key)
        .args(server_args(&dir.join("model.gguf"), port))
        .current_dir(dir.join("engine"))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // Minimum the Windows loader needs; nothing else from our environment reaches the engine.
        for k in ["SystemRoot", "windir", "TEMP", "TMP"] {
            if let Some(v) = std::env::var_os(k) {
                cmd.env(k, v);
            }
        }
        cmd.creation_flags(0x0800_0000);
    }
    let child = cmd
        .spawn()
        .map_err(|_| "Impossible de lancer le moteur de l'assistant.")?;
    tie_to_app_lifetime(&child);
    *st.child.lock().map_err(|_| "Assistant occupé.")? = Some(child);
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(3))
        .build()
        .map_err(|_| "Réseau local indisponible.")?;
    for _ in 0..180 {
        tokio::time::sleep(Duration::from_secs(1)).await;
        let exited = st
            .child
            .lock()
            .map(|mut c| {
                c.as_mut()
                    .map(|c| c.try_wait().ok().flatten().is_some())
                    .unwrap_or(true)
            })
            .unwrap_or(true);
        if exited {
            st.stop();
            return Err("Le moteur de l'assistant s'est arrêté (mémoire insuffisante ?).".into());
        }
        if client
            .get(format!("http://127.0.0.1:{port}/health"))
            .send()
            .await
            .map(|r| r.status().is_success())
            .unwrap_or(false)
        {
            *st.server.lock().map_err(|_| "Assistant occupé.")? = Some((port, key.clone()));
            return Ok((port, key));
        }
    }
    st.stop();
    Err("Le moteur de l'assistant n'a pas démarré à temps.".into())
}

#[derive(Deserialize)]
pub struct ChatMessage {
    role: String,
    content: String,
}
#[derive(Serialize, Clone)]
#[serde(tag = "event", rename_all = "lowercase")]
pub enum ChatEvent {
    Delta { text: String },
    Done,
}
pub fn validate_messages(m: &[ChatMessage]) -> Result<(), String> {
    if m.is_empty()
        || m.len() > 20
        || m.iter().map(|x| x.content.len()).sum::<usize>() > 60_000
        || m.iter()
            .any(|x| !["system", "user", "assistant"].contains(&x.role.as_str()))
    {
        return Err("Question invalide.".into());
    }
    Ok(())
}
/// Extracts text deltas from a chunk of an OpenAI-style SSE stream; returns (deltas, finished).
pub fn parse_sse(buf: &mut String) -> (Vec<String>, bool) {
    let mut out = vec![];
    let mut done = false;
    while let Some(i) = buf.find('\n') {
        let line = buf[..i].trim().to_string();
        buf.drain(..=i);
        let Some(data) = line.strip_prefix("data:") else {
            continue;
        };
        let data = data.trim();
        if data == "[DONE]" {
            done = true;
            continue;
        }
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(data) {
            if let Some(t) = v["choices"][0]["delta"]["content"].as_str() {
                if !t.is_empty() {
                    out.push(t.to_string());
                }
            }
        }
    }
    (out, done)
}
async fn chat(
    port: u16,
    key: &str,
    messages: &[ChatMessage],
    on_event: &Channel<ChatEvent>,
    cancel: &(dyn Fn() -> bool + Sync),
) -> Result<(), String> {
    let body = serde_json::json!({
        "model": "local", "stream": true, "temperature": 0.4, "max_tokens": 1200,
        "chat_template_kwargs": {"enable_thinking": false},
        "messages": messages.iter().map(|m| serde_json::json!({"role": m.role, "content": m.content})).collect::<Vec<_>>()
    });
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(5))
        .read_timeout(Duration::from_secs(300))
        .build()
        .map_err(|_| "Réseau local indisponible.")?;
    let resp = client
        .post(format!("http://127.0.0.1:{port}/v1/chat/completions"))
        .bearer_auth(key)
        .json(&body)
        .send()
        .await
        .map_err(|_| "L'assistant ne répond pas.")?;
    if !resp.status().is_success() {
        return Err("L'assistant a refusé la question (contexte trop long ?).".into());
    }
    let mut stream = resp.bytes_stream();
    let mut buf = String::new();
    while let Some(c) = stream.next().await {
        buf.push_str(&String::from_utf8_lossy(
            &c.map_err(|_| "Réponse interrompue.")?,
        ));
        let (deltas, done) = parse_sse(&mut buf);
        for t in deltas {
            let _ = on_event.send(ChatEvent::Delta { text: t });
        }
        if done || cancel() {
            break;
        }
    }
    let _ = on_event.send(ChatEvent::Done);
    Ok(())
}
/// Closing the assistant window stops the generation (dropping the stream makes the engine stop).
#[tauri::command]
pub fn ai_cancel_ask(st: State<AiState>, request_id: String) {
    if let Ok(mut a) = st.ask.lock() {
        if a.0 == request_id {
            a.1 = true;
        }
    }
}
fn ask_cancelled(st: &AiState, id: &str) -> bool {
    st.ask.lock().map(|a| a.0 != id || a.1).unwrap_or(true)
}
#[tauri::command]
pub async fn ai_ask(
    app: tauri::AppHandle,
    st: State<'_, AiState>,
    messages: Vec<ChatMessage>,
    request_id: String,
    on_event: Channel<ChatEvent>,
) -> Result<(), String> {
    validate_messages(&messages)?;
    // Registered BEFORE the (slow) engine start so that an early cancel of this very question counts.
    *st.ask.lock().map_err(|_| "Assistant occupé.")? = (request_id.clone(), false);
    let (port, key) = ensure_running(&app, &st).await?;
    if ask_cancelled(&st, &request_id) {
        return Ok(());
    }
    chat(port, &key, &messages, &on_event, &|| {
        ask_cancelled(&st, &request_id)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;

    #[test]
    fn redirects_only_to_expected_hosts() {
        let u = |s: &str| reqwest::Url::parse(s).unwrap();
        assert!(redirect_allowed(&u("https://cas-bridge.xethub.hf.co/x")));
        assert!(redirect_allowed(&u(
            "https://release-assets.githubusercontent.com/x"
        )));
        assert!(redirect_allowed(&u("https://huggingface.co/x")));
        assert!(!redirect_allowed(&u("http://huggingface.co/x")));
        assert!(!redirect_allowed(&u("https://evilhuggingface.co/x")));
        assert!(!redirect_allowed(&u("https://example.com/x")));
        assert!(!redirect_allowed(&u("https://github.com.evil.io/x")));
    }
    #[test]
    fn tree_digest_is_canonical() {
        let mut m = std::collections::BTreeMap::new();
        m.insert("a".to_string(), "1".to_string());
        m.insert("b".to_string(), "2".to_string());
        assert_eq!(
            tree_digest(&m),
            hex::encode(Sha256::digest(b"a\t1\nb\t2\n"))
        );
        assert!(engine_for("linux", "x86_64").unwrap().tree_sha256.len() == 64);
    }
    #[test]
    fn stale_window_cannot_cancel_a_newer_question() {
        let st = AiState::default();
        *st.ask.lock().unwrap() = ("new".into(), false);
        // what ai_cancel_ask does for a given id
        let cancel = |id: &str| {
            let mut a = st.ask.lock().unwrap();
            if a.0 == id {
                a.1 = true;
            }
        };
        cancel("old");
        assert!(!ask_cancelled(&st, "new"));
        assert!(ask_cancelled(&st, "old"), "an overtaken question stops");
        cancel("new");
        assert!(ask_cancelled(&st, "new"));
    }
    #[test]
    fn install_manifest_detects_tampering() {
        let d = tempfile::tempdir().unwrap();
        let e = d.path().join("engine");
        fs::create_dir_all(&e).unwrap();
        fs::write(e.join("llama-server"), b"bin").unwrap();
        fs::write(e.join("libx"), b"lib").unwrap();
        fs::File::create(d.path().join("model.gguf"))
            .unwrap()
            .set_len(MODEL_SIZE)
            .unwrap();
        write_manifest(d.path()).unwrap();
        let pin = tree_digest(&hash_tree(&e).unwrap());
        verify_install(d.path(), &pin).unwrap();
        fs::write(e.join("libx"), b"evil").unwrap();
        assert!(verify_install(d.path(), &pin).is_err());
        // Rewriting the manifest to match tampered files is not enough: the digest is pinned in the code.
        write_manifest(d.path()).unwrap();
        assert!(verify_install(d.path(), &pin).is_err());
        fs::write(e.join("libx"), b"lib").unwrap();
        write_manifest(d.path()).unwrap();
        verify_install(d.path(), &pin).unwrap();
        fs::write(e.join("extra"), b"x").unwrap();
        assert!(verify_install(d.path(), &pin).is_err());
        fs::remove_file(e.join("extra")).unwrap();
        fs::File::create(d.path().join("model.gguf"))
            .unwrap()
            .set_len(MODEL_SIZE - 1)
            .unwrap();
        assert!(verify_install(d.path(), &pin).is_err());
    }
    #[test]
    fn pinned_constants_are_sane() {
        assert_eq!(MODEL_SHA256.len(), 64);
        assert!(MODEL_URL.contains("/resolve/bb4eab691eb54530d05457755803fd0153adbe06/"));
        for (os, arch) in [
            ("macos", "aarch64"),
            ("macos", "x86_64"),
            ("windows", "x86_64"),
            ("windows", "aarch64"),
            ("linux", "x86_64"),
            ("linux", "aarch64"),
        ] {
            let e = engine_for(os, arch).unwrap();
            assert_eq!(e.sha256.len(), 64);
            assert!(e.file.contains(ENGINE_TAG));
            assert!(engine_url(&e)
                .starts_with("https://github.com/ggml-org/llama.cpp/releases/download/"));
        }
        assert!(engine_for("freebsd", "x86_64").is_none());
    }
    #[test]
    fn sha256_of_known_content() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("f");
        fs::write(&p, b"abc").unwrap();
        assert_eq!(
            sha256_file(&p).unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
    /// Tiny HTTP server with Range support; `drop_after` cuts the first answer to simulate an interruption.
    fn serve(data: Vec<u8>, drop_after: Option<usize>) -> u16 {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            let mut first = true;
            for s in l.incoming() {
                let mut s = s.unwrap();
                let mut r = BufReader::new(s.try_clone().unwrap());
                let mut start = 0usize;
                loop {
                    let mut line = String::new();
                    r.read_line(&mut line).unwrap();
                    if line.trim().is_empty() {
                        break;
                    }
                    if let Some(v) = line.to_lowercase().strip_prefix("range: bytes=") {
                        start = v.trim().trim_end_matches('-').parse().unwrap();
                    }
                }
                let body = &data[start..];
                let head = if start > 0 {
                    format!("HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len())
                } else {
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    )
                };
                let _ = s.write_all(head.as_bytes());
                let cut = if first {
                    drop_after.unwrap_or(body.len()).min(body.len())
                } else {
                    body.len()
                };
                first = false;
                let _ = s.write_all(&body[..cut]);
            }
        });
        port
    }
    #[tokio::test]
    async fn download_resumes_and_verifies() {
        let data: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
        let sha = hex::encode(Sha256::digest(&data));
        let port = serve(data.clone(), Some(70_000));
        let d = tempfile::tempdir().unwrap();
        let dest = d.path().join("m.gguf");
        let cancel = AtomicBool::new(false);
        let url = format!("http://127.0.0.1:{port}/m");
        let first = download_verified(
            &url,
            &dest,
            &sha,
            data.len() as u64,
            "model",
            &cancel,
            &|_| {},
        )
        .await;
        assert!(first.is_err());
        assert_eq!(
            fs::metadata(dest.with_extension("part")).unwrap().len(),
            70_000
        );
        download_verified(
            &url,
            &dest,
            &sha,
            data.len() as u64,
            "model",
            &cancel,
            &|_| {},
        )
        .await
        .unwrap();
        assert_eq!(fs::read(&dest).unwrap(), data);
        assert!(!dest.with_extension("part").exists());
    }
    #[tokio::test]
    async fn wrong_hash_deletes_file() {
        let data = vec![7u8; 5000];
        let port = serve(data.clone(), None);
        let d = tempfile::tempdir().unwrap();
        let dest = d.path().join("m.gguf");
        let r = download_verified(
            &format!("http://127.0.0.1:{port}/m"),
            &dest,
            &"0".repeat(64),
            5000,
            "model",
            &AtomicBool::new(false),
            &|_| {},
        )
        .await;
        assert!(r.unwrap_err().contains("SHA-256"));
        assert!(!dest.exists() && !dest.with_extension("part").exists());
    }
    #[test]
    fn extract_rejects_traversal_and_flattens() {
        let d = tempfile::tempdir().unwrap();
        let zp = d.path().join("a.zip");
        {
            let mut z = zip::ZipWriter::new(fs::File::create(&zp).unwrap());
            z.start_file("llama-server.exe", zip::write::SimpleFileOptions::default())
                .unwrap();
            z.write_all(b"x").unwrap();
            z.finish().unwrap();
        }
        let out = d.path().join("out");
        extract_engine(&zp, &out).unwrap();
        assert!(out.join("llama-server.exe").exists());
        let tp = d.path().join("a.tar.gz");
        {
            let gz = flate2::write::GzEncoder::new(
                fs::File::create(&tp).unwrap(),
                flate2::Compression::fast(),
            );
            let mut t = tar::Builder::new(gz);
            let mut h = tar::Header::new_gnu();
            h.set_size(1);
            h.set_mode(0o755);
            h.set_cksum();
            t.append_data(&mut h, "llama-b1/llama-server", &b"x"[..])
                .unwrap();
            t.into_inner().unwrap().finish().unwrap();
        }
        let out2 = d.path().join("out2");
        extract_engine(&tp, &out2).unwrap();
        assert!(out2.join("llama-server").exists());
    }
    #[test]
    fn sse_parsing_and_validation() {
        let mut b = "data: {\"choices\":[{\"delta\":{\"content\":\"Bon\"}}]}\n\ndata: {\"choices\":[{\"delta\":{\"content\":\"jour\"}}]}\ndata: [DONE]\n".to_string();
        let (d, done) = parse_sse(&mut b);
        assert_eq!(d, vec!["Bon", "jour"]);
        assert!(done);
        let mut partial = "data: {\"choices\":[{\"del".to_string();
        assert!(parse_sse(&mut partial).0.is_empty());
        assert!(validate_messages(&[]).is_err());
        assert!(validate_messages(&[ChatMessage {
            role: "tool".into(),
            content: "x".into()
        }])
        .is_err());
        assert!(validate_messages(&[ChatMessage {
            role: "user".into(),
            content: "x".into()
        }])
        .is_ok());
    }
    #[cfg(unix)]
    #[test]
    fn watchdog_kills_engine_when_parent_dies() {
        let mut parent = Command::new("sleep").arg("2").spawn().unwrap();
        let mut engine = Command::new("sleep").arg("60").spawn().unwrap();
        spawn_watchdog(parent.id(), engine.id());
        parent.wait().unwrap();
        let end = std::time::Instant::now() + Duration::from_secs(10);
        while engine.try_wait().unwrap().is_none() {
            assert!(std::time::Instant::now() < end, "engine still alive");
            std::thread::sleep(Duration::from_millis(200));
        }
    }
    #[test]
    fn server_is_local_and_keyed() {
        let a = server_args(Path::new("/m.gguf"), 5555);
        let s = a.join(" ");
        assert!(
            s.contains("--host 127.0.0.1") && s.contains("--port 5555") && s.contains("--no-slots")
        );
        assert!(!s.contains("api-key"), "the key travels by environment");
        assert_ne!(random_key(), random_key());
        assert!(random_key().len() >= 64);
    }
}
