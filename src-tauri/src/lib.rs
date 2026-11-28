mod account;
mod export;
mod lcu;
mod library;
mod outputs;
mod update;

use account::Account;
use lcu::Lcu;
use library::{Game, Recording, Summary};
use outputs::Artifact;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Mutex,
};
use tauri::{AppHandle, Manager};

#[derive(Default)]
struct LibraryState {
    listing: Mutex<Option<Listing>>,
    job: Mutex<()>,
}
struct Listing {
    folder: PathBuf,
    owner: String,
    recordings: Vec<Recording>,
}
impl Listing {
    fn recording(&self, folder: &Path, owner: &str, path: &Path) -> Result<Recording, String> {
        if folder != self.folder || !self.owner.eq_ignore_ascii_case(owner) {
            return Err("账号或目录已切换，请刷新。".into());
        }
        self.recordings
            .iter()
            .find(|r| r.path == path && r.owner.eq_ignore_ascii_case(owner))
            .cloned()
            .ok_or_else(|| "不在当前登录账号的录像列表中。".into())
    }
}
#[derive(Serialize)]
struct Row {
    path: PathBuf,
    name: String,
    start: i64,
    summary: Option<Summary>,
    outputs: Vec<String>,
}
#[derive(Default, Serialize)]
struct View {
    folder: Option<PathBuf>,
    accounts: Vec<Account>,
    account: Option<Account>,
    rows: Vec<Row>,
    notice: Option<String>,
}

// v0.5.1 saved an automatic default and a manual choice in the same format.
// Start with a new preference, written ONLY by a successful native folder picker.
fn settings(app: &AppHandle) -> Result<PathBuf, String> {
    Ok(app
        .path()
        .app_config_dir()
        .map_err(|e| e.to_string())?
        .join("user-selected-folder.json"))
}
fn cache_dir(app: &AppHandle) -> Result<PathBuf, String> {
    Ok(app
        .path()
        .app_cache_dir()
        .map_err(|e| e.to_string())?
        .join("matches-v1"))
}
fn configured_folder(file: &Path) -> Result<Option<PathBuf>, String> {
    match fs::read(file) {
        Ok(b) => serde_json::from_slice(&b)
            .map(Some)
            .map_err(|_| "目录设置无效，请重新选择文件夹。".into()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("无法读取目录设置：{e}")),
    }
}

#[tauri::command]
async fn choose_folder(app: AppHandle) -> Result<bool, String> {
    let file = settings(&app)?;
    let mut dialog = rfd::AsyncFileDialog::new().set_title("选择英雄时刻录像文件夹");
    if let Ok(Some(p)) = configured_folder(&file) {
        if p.is_dir() {
            dialog = dialog.set_directory(p);
        }
    }
    let Some(picked) = dialog.pick_folder().await else {
        return Ok(false);
    };
    library::save_json(&file, &picked.path())?;
    *app.state::<LibraryState>()
        .listing
        .lock()
        .map_err(|_| "无法更新录像列表")? = None;
    Ok(true)
}

#[tauri::command]
async fn logged_accounts() -> Result<Vec<Account>, String> {
    tauri::async_runtime::spawn_blocking(|| {
        Ok(Lcu::sessions()?.into_iter().map(|s| s.account).collect())
    })
    .await
    .map_err(|e| e.to_string())?
}

fn sync_games(
    recordings: &[Recording],
    cache: &Path,
    client: &Lcu,
) -> Result<Vec<Option<Game>>, String> {
    let mut games: Vec<_> = recordings.iter().map(|r| r.cached(cache)).collect();
    let pending: Vec<_> = recordings
        .iter()
        .zip(&games)
        .filter_map(|(r, g)| g.is_none().then_some(r))
        .collect();
    if !pending.is_empty() {
        let history = client.games_for(&pending, &client.champions());
        for (r, g) in recordings.iter().zip(&mut games) {
            if g.is_none() {
                if let Some(found) = r.match_game(&history) {
                    library::save_json(&r.cache_path(cache), found)?;
                    *g = Some(found.clone());
                }
            }
        }
    }
    Ok(games)
}

fn load(app: AppHandle, selected: Option<String>) -> Result<View, String> {
    let state = app.state::<LibraryState>();
    *state.listing.lock().map_err(|_| "无法更新录像列表")? = None;
    let mut view = View::default();
    let folder = configured_folder(&settings(&app)?);
    view.folder = folder.as_ref().ok().cloned().flatten();
    let sessions = match Lcu::sessions() {
        Ok(s) => s,
        Err(e) => {
            view.notice = Some(folder.err().unwrap_or(e));
            return Ok(view);
        }
    };
    view.accounts = sessions.iter().map(|s| s.account.clone()).collect();
    let Some(client) = sessions
        .iter()
        .find(|s| selected.as_deref() == Some(&s.account.puuid))
        .or(sessions.first())
    else {
        return Ok(view);
    };
    view.account = Some(client.account.clone());
    let root = match folder {
        Ok(Some(p)) => p,
        Ok(None) => return Ok(view),
        Err(e) => {
            view.notice = Some(e);
            return Ok(view);
        }
    };
    let recordings = match library::scan(&root, &client.account.puuid) {
        Ok(r) => r,
        Err(e) => {
            view.notice = Some(e);
            return Ok(view);
        }
    };
    let games = sync_games(&recordings, &cache_dir(&app)?, client)?;
    // History queries can take a while. Never publish a list for a session that logged out meanwhile.
    client.verify()?;
    if games.iter().any(Option::is_none) {
        view.notice = Some("部分本账号录像尚未匹配到可核实的战绩。".into());
    }
    view.rows = recordings
        .iter()
        .zip(games)
        .map(|(r, g)| Row {
            path: r.path.clone(),
            name: r
                .path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            start: r.start,
            outputs: g
                .as_ref()
                .map(|g| {
                    g.outputs
                        .iter()
                        .filter(|a| a.resolve(&r.path).is_ok())
                        .map(|a| a.name.clone())
                        .collect()
                })
                .unwrap_or_default(),
            summary: g.map(|g| g.summary),
        })
        .collect();
    *state.listing.lock().map_err(|_| "无法更新录像列表")? = Some(Listing {
        folder: root,
        owner: client.account.puuid.clone(),
        recordings,
    });
    Ok(view)
}
#[tauri::command]
async fn list_recordings(app: AppHandle, account_id: Option<String>) -> Result<View, String> {
    tauri::async_runtime::spawn_blocking(move || load(app, account_id))
        .await
        .map_err(|e| e.to_string())?
}

/// All actions (including on cached exports) require the chosen directory, the
/// current listing AND an independently authenticated live session for this PUUID.
fn authorized_game(
    app: &AppHandle,
    client: &Lcu,
    path: &Path,
) -> Result<(Recording, PathBuf, Game), String> {
    let root = configured_folder(&settings(app)?)?.ok_or("请先选择录像文件夹。")?;
    let r = app
        .state::<LibraryState>()
        .listing
        .lock()
        .map_err(|_| "无法读取录像列表")?
        .as_ref()
        .ok_or("请刷新录像列表。")?
        .recording(&root, &client.account.puuid, path)?;
    if !r.unchanged() {
        return Err("录像已移动或发生变化，请刷新。".into());
    }
    let cache = cache_dir(app)?;
    let g = r
        .cached(&cache)
        .ok_or("未取得当前账号的对局数据，请刷新。")?;
    let key = r.cache_path(&cache);
    Ok((r, key, g))
}

#[tauri::command]
async fn export_highlight(
    app: AppHandle,
    account_id: String,
    path: PathBuf,
) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<LibraryState>();
        let _job = state.job.try_lock().map_err(|_| "已有操作正在进行。")?;
        let c = Lcu::require(&account_id)?;
        let (r, key, mut g) = authorized_game(&app, &c, &path)?;
        if g.events_ms.is_none() {
            g.events_ms = Some(c.events(&g)?);
            library::save_json(&key, &g)?;
        }
        c.verify()?;
        let out = export::export(&r.path, g.events_ms.as_deref().unwrap_or_default())?;
        let receipt = Artifact::capture(&r.path, &out)
            .map_err(|e| format!("视频已保存到 {}，但未能登记：{e}", out.display()))?;
        let name = receipt.name.clone();
        g.outputs
            .retain(|a| a.name != name && a.resolve(&r.path).is_ok());
        g.outputs.push(receipt);
        library::save_json(&key, &g)
            .map_err(|e| format!("视频已保存到 {}，但记录更新失败：{e}", out.display()))?;
        c.verify()?;
        Ok(name)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum OutputAction {
    Open,
    Folder,
    Delete,
}
#[tauri::command]
async fn manage_highlight(
    app: AppHandle,
    account_id: String,
    path: PathBuf,
    name: String,
    action: OutputAction,
) -> Result<bool, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<LibraryState>();
        let _job = state.job.try_lock().map_err(|_| "已有操作正在进行。")?;
        let c = Lcu::require(&account_id)?;
        let (r, key, mut g) = authorized_game(&app, &c, &path)?;
        let receipt = g
            .outputs
            .iter()
            .find(|a| a.name == name)
            .ok_or("这不是已登记的集锦。")?;
        let file = receipt.resolve(&r.path)?;
        match action {
            OutputAction::Open => outputs::open(&file)?,
            OutputAction::Folder => outputs::open(file.parent().ok_or("无法定位集锦目录。")?)?,
            OutputAction::Delete => {
                let mut question = rfd::MessageDialog::new()
                    .set_title("删除集锦？")
                    .set_level(rfd::MessageLevel::Warning)
                    .set_description(format!(
                        "将永久删除以下集锦，原录像不会删除。\n\n{}",
                        file.display()
                    ))
                    .set_buttons(rfd::MessageButtons::YesNo);
                if let Some(window) = app.get_webview_window("main") {
                    question = question.set_parent(&window);
                }
                if question.show() != rfd::MessageDialogResult::Yes {
                    return Ok(false);
                }
                // Both login and the file may change while the confirmation dialog is open.
                c.verify()?;
                let _ = authorized_game(&app, &c, &path)?;
                fs::remove_file(receipt.resolve(&r.path)?)
                    .map_err(|e| format!("无法删除集锦（若正在播放，请先关闭）：{e}"))?;
                g.outputs.retain(|a| a.name != name);
                library::save_json(&key, &g)
                    .map_err(|e| format!("集锦已删除，但记录更新失败：{e}"))?;
            }
        }
        Ok(true)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn about_readme() -> &'static str {
    include_str!(concat!(env!("OUT_DIR"), "/readme.html"))
}

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .manage(LibraryState::default())
        .invoke_handler(tauri::generate_handler![
            choose_folder,
            logged_accounts,
            list_recordings,
            export_highlight,
            manage_highlight,
            update::available_update,
            about_readme
        ])
        .run(tauri::generate_context!())
        .expect("启动失败");
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn no_implicit_folder_or_legacy_auto_import() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("lolhighlight");
        fs::create_dir(&root).unwrap();
        library::save_json(&t.path().join("recording-folder.json"), &root).unwrap();
        let pref = t.path().join("user-selected-folder.json");
        assert_eq!(configured_folder(&pref).unwrap(), None);
        assert!(!pref.exists());
        let sub = root.join("account").join("record");
        library::save_json(&pref, &sub).unwrap();
        assert_eq!(configured_folder(&pref).unwrap(), Some(sub));
        library::save_json(&pref, &root).unwrap();
        assert_eq!(configured_folder(&pref).unwrap(), Some(root));
    }
    #[test]
    fn stale_listing_does_not_authorize_actions() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path();
        let dir = root.join("owner-a").join("record");
        fs::create_dir_all(&dir).unwrap();
        let p = dir.join("record20261114-213207.mp4");
        fs::write(&p, b"game").unwrap();
        let l = Listing {
            folder: root.to_owned(),
            owner: "owner-a".into(),
            recordings: library::scan(root, "owner-a").unwrap(),
        };
        assert!(l.recording(root, "owner-a", &p).is_ok());
        assert!(l.recording(root, "owner-b", &p).is_err());
        assert!(l.recording(&dir, "owner-a", &p).is_err());
        assert!(l
            .recording(root, "owner-a", &dir.join("other.mp4"))
            .is_err());
    }
    #[test]
    #[ignore = "Set LOL_RECORD_TEST_ROOT to a native root and log into the recording account"]
    fn live_logged_account_only() {
        let root = PathBuf::from(std::env::var_os("LOL_RECORD_TEST_ROOT").unwrap());
        let tmp = tempfile::tempdir().unwrap();
        let c = Lcu::sessions().unwrap().remove(0);
        let r = library::scan(&root, &c.account.puuid).unwrap();
        let games = sync_games(&r, tmp.path(), &c).unwrap();
        assert!(games.iter().flatten().count() > 20);
        assert!(r.iter().all(|r| r.owner == c.account.puuid));
        assert!(games.iter().flatten().all(|g| g.owner == c.account.puuid));
        let g = games
            .iter()
            .flatten()
            .find(|g| g.summary.kills + g.summary.assists > 0)
            .unwrap();
        assert_eq!(
            c.events(g).unwrap().len() as u64,
            g.summary.kills + g.summary.assists
        );
        assert!(Lcu::require("not-a-logged-in-account").is_err());
        c.verify().unwrap();
        eprintln!(
            "Active account only: {} recordings, {} matches",
            r.len(),
            games.iter().flatten().count()
        );
    }
}
