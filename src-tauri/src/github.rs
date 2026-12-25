//! GitHub backups: every repository of your account, with all history, and the files of its releases.
//!
//! A separate module. To take it out: delete this file and ui/github.js + ui/github.css, remove `mod github;`,
//! the `github::` commands and `github::start` in lib.rs, the github lines in tools/mkui.py and index.html,
//! and gix in Cargo.toml. Nothing else in Emu Vault calls into it.
//!
//! Layout of the folder (default <main folder>/GitHub):
//!   <owner>/<repo>/repo.git            a full copy (bare git repository): all branches, tags and history
//!   <owner>/<repo>/wiki.git            the wiki, when the repository has one
//!   <owner>/<repo>/releases/<tag>/…    the files of each release (ISOs, .sh, .deb, …)
//!   _emuvault/                         Emu Vault's own list and checks
//! Git runs inside the app (gitoxide), so no git needs to be installed. The token is only kept in
//! github.json in the settings folder; it never goes into a repository's own settings.

use crate::{store, Core};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock};
use tauri::{Emitter, Manager};

const UA: &str = "EmuVault (GitHub backups)";
/// The settings that are folders on this computer (Emu Vault on a stick).
const GH_HERE: &[&str] = &["dir"];

fn api_base() -> String {
    std::env::var("EMUVAULT_GH_API").ok().filter(|v| !v.is_empty()).unwrap_or_else(|| "https://api.github.com".into()).trim_end_matches('/').to_string()
}
fn git_base() -> String {
    std::env::var("EMUVAULT_GH_GIT").ok().filter(|v| !v.is_empty()).unwrap_or_else(|| "https://github.com".into()).trim_end_matches('/').to_string()
}

// ------------------------------------------------------------------ settings (own file)

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct GhCfg {
    pub on: bool,
    /// empty = <main folder>/GitHub
    pub dir: String,
    /// a read-only token: private repositories too. Empty = only the public repositories of `user`.
    pub token: String,
    pub user: String,
    pub forks: bool,
    pub wiki: bool,
    /// release files: "all", "3", "1", "none"
    pub rel: String,
    /// check GitHub once a day while Emu Vault runs
    pub daily: bool,
    /// back up what's new by itself after the check
    pub auto: bool,
    pub notify: bool,
    pub last_check: String,
    pub last_check_ts: i64,
}
impl Default for GhCfg {
    fn default() -> Self {
        GhCfg {
            on: false,
            dir: String::new(),
            token: String::new(),
            user: String::new(),
            forks: true,
            wiki: true,
            rel: "all".into(),
            daily: true,
            auto: true,
            notify: true,
            last_check: String::new(),
            last_check_ts: 0,
        }
    }
}

fn cfg_path() -> PathBuf {
    store::app_dir().join("github.json")
}
fn cfg() -> MutexGuard<'static, GhCfg> {
    static C: OnceLock<Mutex<GhCfg>> = OnceLock::new();
    C.get_or_init(|| {
        let c: GhCfg = std::fs::read_to_string(cfg_path()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        Mutex::new(crate::stick::here_in("github.json", GH_HERE, c))
    })
    .lock()
    .unwrap_or_else(|e| e.into_inner())
}
fn save(c: &GhCfg) -> Result<(), String> {
    crate::stick::here_out("github.json", GH_HERE, c);
    store::write_json(&cfg_path(), c)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(cfg_path(), std::fs::Permissions::from_mode(0o600));
    }
    Ok(())
}
fn now_ts() -> i64 {
    chrono::Local::now().timestamp()
}
fn gh_dir(core: &Core) -> PathBuf {
    let d = cfg().dir.clone();
    if d.trim().is_empty() {
        Path::new(&core.cfg.lock().unwrap().root).join("GitHub")
    } else {
        PathBuf::from(d.trim())
    }
}
fn meta_dir(dir: &Path) -> PathBuf {
    dir.join("_emuvault")
}

// ------------------------------------------------------------------ what we know (in the folder itself)

#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default)]
struct Asset {
    id: u64,
    name: String,
    size: u64,
    /// sha256 in hex, when GitHub gives it
    sha256: String,
    api_url: String,
    dl_url: String,
}
#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default)]
struct Rel {
    tag: String,
    name: String,
    date: String,
    assets: Vec<Asset>,
}
#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default)]
struct Repo {
    full: String,
    owner: String,
    name: String,
    private: bool,
    fork: bool,
    archived: bool,
    branch: String,
    pushed: String,
    has_wiki: bool,
    url: String,
    /// newest first
    rels: Vec<Rel>,
    /// not in the list from GitHub anymore: your copy stays
    gone: bool,
    // our side
    /// `pushed` at the last good copy
    got_pushed: String,
    got_at: String,
    err: String,
    /// "" = not tried, "ok", "none" (no wiki on GitHub)
    wiki_st: String,
}
#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default)]
struct List {
    login: String,
    repos: Vec<Repo>,
}
#[derive(Serialize, Deserialize, Clone, Default)]
struct Checked {
    size: u64,
    mtime: i64,
    sha256: String,
}

fn list_path(dir: &Path) -> PathBuf {
    meta_dir(dir).join("github-list.json")
}
fn checked_path(dir: &Path) -> PathBuf {
    meta_dir(dir).join("github-checked.json")
}
fn list_lock() -> MutexGuard<'static, ()> {
    static L: Mutex<()> = Mutex::new(());
    L.lock().unwrap_or_else(|e| e.into_inner())
}
fn load_list(dir: &Path) -> List {
    std::fs::read_to_string(list_path(dir)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}
fn save_list(dir: &Path, l: &List) {
    let _ = store::write_json(&list_path(dir), l);
}
/// Change one repository in the saved list (the list may have been read again meanwhile).
fn update_repo(dir: &Path, full: &str, f: impl FnOnce(&mut Repo)) {
    let _g = list_lock();
    let mut l = load_list(dir);
    if let Some(r) = l.repos.iter_mut().find(|r| r.full == full) {
        f(r);
        save_list(dir, &l);
    }
}
fn load_checked(dir: &Path) -> HashMap<String, Checked> {
    std::fs::read_to_string(checked_path(dir)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}
fn put_checked(dir: &Path, rel: &str, c: Checked) {
    let _g = list_lock();
    let mut m = load_checked(dir);
    m.insert(rel.to_string(), c);
    let _ = store::write_json(&checked_path(dir), &m);
}
fn mtime(p: &Path) -> i64 {
    std::fs::metadata(p).ok().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs() as i64).unwrap_or(0)
}

fn repo_dir(dir: &Path, r: &Repo) -> PathBuf {
    dir.join(store::safe(&r.owner)).join(store::safe(&r.name))
}
fn asset_rel(r: &Repo, rel: &Rel, a: &Asset) -> String {
    format!("{}/{}/releases/{}/{}", store::safe(&r.owner), store::safe(&r.name), store::safe(&rel.tag), store::safe(&a.name))
}
/// The releases whose files are kept, by the setting.
fn wanted<'a>(r: &'a Repo, how: &str) -> &'a [Rel] {
    let n = match how {
        "none" => 0,
        "1" => 1,
        "3" => 3,
        _ => usize::MAX,
    };
    &r.rels[..r.rels.len().min(n)]
}

// ------------------------------------------------------------------ GitHub's API

/// Tests only: trust one more certificate (EMUVAULT_EXTRA_CA, a PEM file), for a test server or proxy.
fn extra_ca(b: reqwest::ClientBuilder) -> reqwest::ClientBuilder {
    match std::env::var("EMUVAULT_EXTRA_CA").ok().and_then(|p| std::fs::read(p).ok()).and_then(|pem| reqwest::Certificate::from_pem_bundle(&pem).ok()) {
        Some(certs) => certs.into_iter().fold(b, |b, c| b.add_root_certificate(c)),
        None => b,
    }
}
fn api_client() -> &'static reqwest::Client {
    static C: OnceLock<reqwest::Client> = OnceLock::new();
    C.get_or_init(|| {
        extra_ca(reqwest::Client::builder().user_agent(UA).connect_timeout(std::time::Duration::from_secs(20)).timeout(std::time::Duration::from_secs(60)))
            .build()
            .unwrap()
    })
}
/// Downloads: no limit on the whole download (an ISO can take hours), only on silence.
fn dl_client() -> &'static reqwest::Client {
    static C: OnceLock<reqwest::Client> = OnceLock::new();
    C.get_or_init(|| {
        extra_ca(reqwest::Client::builder().user_agent(UA).connect_timeout(std::time::Duration::from_secs(20)).read_timeout(std::time::Duration::from_secs(90)))
            .build()
            .unwrap()
    })
}

async fn api_get(token: &str, path: &str) -> Result<serde_json::Value, String> {
    let url = if path.starts_with("http") { path.to_string() } else { format!("{}{}", api_base(), path) };
    let mut rq = api_client().get(&url).header("Accept", "application/vnd.github+json").header("X-GitHub-Api-Version", "2022-11-28");
    if !token.is_empty() {
        rq = rq.bearer_auth(token);
    }
    let r = rq.send().await.map_err(|e| format!("GitHub can't be reached: {e}"))?;
    let st = r.status().as_u16();
    if st == 401 {
        return Err("GitHub doesn't accept the token. It may have expired: make a new one in GitHub Settings.".into());
    }
    if st == 403 || st == 429 {
        let left = r.headers().get("x-ratelimit-remaining").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
        let reset = r.headers().get("x-ratelimit-reset").and_then(|v| v.to_str().ok()).and_then(|v| v.parse::<i64>().ok());
        if left == "0" || st == 429 {
            let at = reset
                .and_then(|t| chrono::DateTime::from_timestamp(t, 0))
                .map(|t| t.with_timezone(&chrono::Local).format("%H:%M").to_string())
                .unwrap_or_else(|| "later".into());
            return Err(format!(
                "GitHub asks to wait until {at} (too many questions in an hour{}).",
                if token.is_empty() { "; with a token the limit is much higher" } else { "" }
            ));
        }
        return Err("GitHub refused this (403). Does the token have read access to these repositories?".into());
    }
    if st == 404 {
        return Err("Not found on GitHub (404).".into());
    }
    if !(200..300).contains(&st) {
        return Err(format!("GitHub answered {st}"));
    }
    r.json().await.map_err(|e| format!("GitHub's answer can't be read: {e}"))
}
/// All pages of a list.
async fn api_all(token: &str, path: &str, max_pages: u32) -> Result<Vec<serde_json::Value>, String> {
    let mut out = vec![];
    for page in 1..=max_pages {
        let sep = if path.contains('?') { '&' } else { '?' };
        let v = api_get(token, &format!("{path}{sep}per_page=100&page={page}")).await?;
        let list = v.as_array().cloned().unwrap_or_default();
        let n = list.len();
        out.extend(list);
        if n < 100 {
            break;
        }
    }
    Ok(out)
}
fn s(v: &serde_json::Value, k: &str) -> String {
    v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string()
}
fn b(v: &serde_json::Value, k: &str) -> bool {
    v.get(k).and_then(|x| x.as_bool()).unwrap_or(false)
}
fn repo_of(v: &serde_json::Value) -> Repo {
    Repo {
        full: s(v, "full_name"),
        owner: v.get("owner").map(|o| s(o, "login")).unwrap_or_default(),
        name: s(v, "name"),
        private: b(v, "private"),
        fork: b(v, "fork"),
        archived: b(v, "archived"),
        branch: s(v, "default_branch"),
        pushed: s(v, "pushed_at"),
        has_wiki: b(v, "has_wiki"),
        url: s(v, "html_url"),
        ..Default::default()
    }
}
fn rels_of(list: &[serde_json::Value]) -> Vec<Rel> {
    let mut rels: Vec<Rel> = list
        .iter()
        .filter(|r| !b(r, "draft"))
        .map(|r| Rel {
            tag: s(r, "tag_name"),
            name: s(r, "name"),
            date: s(r, "published_at").chars().take(10).collect(),
            assets: r
                .get("assets")
                .and_then(|a| a.as_array())
                .map(|a| {
                    a.iter()
                        .filter(|x| s(x, "state") != "starter")
                        .map(|x| Asset {
                            id: x.get("id").and_then(|i| i.as_u64()).unwrap_or(0),
                            name: s(x, "name"),
                            size: x.get("size").and_then(|i| i.as_u64()).unwrap_or(0),
                            sha256: s(x, "digest").strip_prefix("sha256:").unwrap_or("").to_lowercase(),
                            api_url: s(x, "url"),
                            dl_url: s(x, "browser_download_url"),
                        })
                        .collect()
                })
                .unwrap_or_default(),
        })
        .collect();
    rels.sort_by(|a, b| b.date.cmp(&a.date));
    rels
}

// ------------------------------------------------------------------ the list: Update list

#[derive(Serialize, Clone, Default)]
pub struct RefreshSum {
    repos: usize,
    need: usize,
    errors: Vec<String>,
}

fn refreshing() -> &'static AtomicBool {
    static R: AtomicBool = AtomicBool::new(false);
    &R
}

async fn refresh(app: &tauri::AppHandle, core: &Core) -> Result<RefreshSum, String> {
    if refreshing().swap(true, Ordering::SeqCst) {
        return Err("The list is already being updated.".into());
    }
    let r = refresh_inner(app, core).await;
    refreshing().store(false, Ordering::SeqCst);
    let _ = app.emit("gh-changed", ());
    r
}
async fn refresh_inner(app: &tauri::AppHandle, core: &Core) -> Result<RefreshSum, String> {
    let (token, user, forks) = {
        let c = cfg();
        (c.token.clone(), c.user.clone(), c.forks)
    };
    if token.is_empty() && user.trim().is_empty() {
        return Err("Connect your GitHub account first, in GitHub › Settings.".into());
    }
    let dir = gh_dir(core);
    std::fs::create_dir_all(meta_dir(&dir)).map_err(|e| format!("The GitHub folder can't be made: {e}"))?;
    let (login, list) = if token.is_empty() {
        let u = user.trim().to_string();
        (u.clone(), api_all("", &format!("/users/{u}/repos?type=owner&sort=full_name"), 20).await?)
    } else {
        let me = api_get(&token, "/user").await?;
        (s(&me, "login"), api_all(&token, "/user/repos?affiliation=owner,collaborator,organization_member&sort=full_name", 20).await?)
    };
    let mut fresh: Vec<Repo> = list.iter().map(repo_of).filter(|r| !r.full.is_empty() && (forks || !r.fork)).collect();
    let mut errors = vec![];
    let n = fresh.len();
    for (i, r) in fresh.iter_mut().enumerate() {
        let _ = app.emit("gh-refresh", serde_json::json!({"at": i + 1, "of": n, "repo": r.full}));
        match api_all(&token, &format!("/repos/{}/releases", r.full), 10).await {
            Ok(v) => r.rels = rels_of(&v),
            Err(e) => {
                errors.push(format!("{}: {e}", r.full));
                r.err = format!("Releases could not be read: {e}");
            }
        }
    }
    {
        let _g = list_lock();
        let old = load_list(&dir);
        for r in fresh.iter_mut() {
            if let Some(o) = old.repos.iter().find(|o| o.full == r.full) {
                r.got_pushed = o.got_pushed.clone();
                r.got_at = o.got_at.clone();
                r.wiki_st = o.wiki_st.clone();
                if r.err.is_empty() {
                    r.err = o.err.clone();
                }
                if r.rels.is_empty() && !o.rels.is_empty() && !r.err.is_empty() {
                    r.rels = o.rels.clone();
                }
            }
        }
        // what you had and is gone from GitHub (or was a fork you no longer follow) stays, marked
        for o in old.repos.iter() {
            if !fresh.iter().any(|r| r.full == o.full) && (o.got_at.len() > 0 || o.gone) {
                let mut k = o.clone();
                k.gone = true;
                fresh.push(k);
            }
        }
        fresh.sort_by(|a, b| a.full.to_lowercase().cmp(&b.full.to_lowercase()));
        save_list(&dir, &List { login: login.clone(), repos: fresh });
    }
    {
        let mut c = cfg();
        c.last_check = store::now();
        c.last_check_ts = now_ts();
        if c.user.is_empty() || !c.token.is_empty() {
            c.user = login.clone();
        }
        let _ = save(&c);
    }
    let v = view_of(core);
    core.log(format!("GitHub: list updated, {} repositories, {} to back up", v.sum.repos, v.sum.need));
    Ok(RefreshSum { repos: v.sum.repos, need: v.sum.need, errors })
}

#[tauri::command]
pub async fn gh_refresh(app: tauri::AppHandle, core: tauri::State<'_, Core>) -> Result<RefreshSum, String> {
    refresh(&app, &core).await
}

// ------------------------------------------------------------------ what the screen shows

#[derive(Serialize, Clone, Default)]
pub struct FView {
    tag: String,
    name: String,
    size: u64,
    disk: u64,
    /// ok (checksum matches) | size (same size, not checked yet / no checksum) | miss | part | bad | changed
    st: String,
    rel: String,
}
#[derive(Serialize, Clone, Default)]
pub struct RView {
    full: String,
    owner: String,
    name: String,
    private: bool,
    fork: bool,
    archived: bool,
    gone: bool,
    url: String,
    branch: String,
    pushed: String,
    got_at: String,
    /// ok | new | upd | rel | bad | err | gone
    st: String,
    /// ok | new | upd
    code: String,
    wiki: String,
    err: String,
    rels: usize,
    files: Vec<FView>,
    /// release files on the drive from releases the setting no longer keeps
    older: usize,
    need_bytes: u64,
    disk: u64,
    folder: String,
}
#[derive(Serialize, Clone, Default)]
pub struct Sum {
    repos: usize,
    ok: usize,
    need: usize,
    files: usize,
    disk: u64,
    need_bytes: u64,
}
#[derive(Serialize, Clone, Default)]
pub struct JobView {
    running: bool,
    stopping: bool,
    repo: String,
    step: String,
    done: u64,
    total: u64,
    speed: u64,
    n: usize,
    of: usize,
    errors: Vec<String>,
    ended: String,
}
#[derive(Serialize, Clone, Default)]
pub struct View {
    on: bool,
    signed: bool,
    has_token: bool,
    user: String,
    dir: String,
    in_main: bool,
    drive_ok: bool,
    last_check: String,
    refreshing: bool,
    settings: serde_json::Value,
    repos: Vec<RView>,
    sum: Sum,
    job: JobView,
}

fn dir_size(p: &Path) -> u64 {
    let mut t = 0;
    if let Ok(rd) = std::fs::read_dir(p) {
        for e in rd.flatten() {
            match e.file_type() {
                Ok(ft) if ft.is_dir() => t += dir_size(&e.path()),
                Ok(ft) if ft.is_file() => t += e.metadata().map(|m| m.len()).unwrap_or(0),
                _ => {}
            }
        }
    }
    t
}
fn part_of(p: &Path) -> PathBuf {
    let mut s = p.as_os_str().to_owned();
    s.push(".part");
    PathBuf::from(s)
}
fn file_view(dir: &Path, checked: &HashMap<String, Checked>, r: &Repo, rel: &Rel, a: &Asset) -> FView {
    let relp = asset_rel(r, rel, a);
    let p = dir.join(&relp);
    let mut f = FView { tag: rel.tag.clone(), name: a.name.clone(), size: a.size, rel: relp.clone(), ..Default::default() };
    match std::fs::metadata(&p) {
        Ok(m) => {
            f.disk = m.len();
            if m.len() != a.size {
                f.st = "changed".into();
            } else {
                match checked.get(&relp).filter(|c| c.size == m.len() && c.mtime == mtime(&p)) {
                    Some(c) if !a.sha256.is_empty() => f.st = if c.sha256 == a.sha256 { "ok".into() } else { "bad".into() },
                    _ => f.st = "size".into(),
                }
            }
        }
        Err(_) => {
            let part = part_of(&p);
            if let Ok(m) = std::fs::metadata(&part) {
                f.disk = m.len();
                f.st = "part".into();
            } else {
                f.st = "miss".into();
            }
        }
    }
    f
}
fn repo_view(dir: &Path, c: &GhCfg, checked: &HashMap<String, Checked>, r: &Repo) -> RView {
    let rd = repo_dir(dir, r);
    let has_code = rd.join("repo.git").join("HEAD").exists();
    let code = if !has_code || r.got_at.is_empty() {
        "new"
    } else if r.got_pushed != r.pushed && !r.gone {
        "upd"
    } else {
        "ok"
    };
    let files: Vec<FView> = if r.gone {
        vec![]
    } else {
        wanted(r, &c.rel).iter().flat_map(|rel| rel.assets.iter().map(move |a| (rel, a))).map(|(rel, a)| file_view(dir, checked, r, rel, a)).collect()
    };
    let mut older = 0;
    if let Ok(rdir) = std::fs::read_dir(rd.join("releases")) {
        for t in rdir.flatten() {
            let tag = t.file_name().to_string_lossy().to_string();
            if !files.iter().any(|f| store::safe(&f.tag) == tag) {
                older += std::fs::read_dir(t.path()).map(|x| x.flatten().count()).unwrap_or(0);
            }
        }
    }
    let need_bytes: u64 = files.iter().filter(|f| f.st != "ok" && f.st != "size").map(|f| f.size.saturating_sub(if f.st == "part" { f.disk } else { 0 })).sum();
    let wiki = if !c.wiki || r.gone {
        String::new()
    } else if rd.join("wiki.git").join("HEAD").exists() {
        "ok".into()
    } else if r.wiki_st == "none" || !r.has_wiki {
        "none".into()
    } else {
        "new".into()
    };
    let st = if r.gone {
        "gone"
    } else if files.iter().any(|f| f.st == "bad") {
        "bad"
    } else if !r.err.is_empty() {
        "err"
    } else if code == "new" {
        "new"
    } else if code == "upd" {
        "upd"
    } else if files.iter().any(|f| f.st != "ok" && f.st != "size") || wiki == "new" {
        "rel"
    } else {
        "ok"
    };
    RView {
        full: r.full.clone(),
        owner: r.owner.clone(),
        name: r.name.clone(),
        private: r.private,
        fork: r.fork,
        archived: r.archived,
        gone: r.gone,
        url: r.url.clone(),
        branch: r.branch.clone(),
        pushed: r.pushed.chars().take(10).collect(),
        got_at: r.got_at.clone(),
        st: st.into(),
        code: code.into(),
        wiki,
        err: r.err.clone(),
        rels: r.rels.len(),
        files,
        older,
        need_bytes,
        disk: dir_size(&rd),
        folder: rd.to_string_lossy().to_string(),
    }
}
fn settings_json(c: &GhCfg) -> serde_json::Value {
    serde_json::json!({"forks": c.forks, "wiki": c.wiki, "rel": c.rel, "daily": c.daily, "auto": c.auto, "notify": c.notify})
}
fn view_of(core: &Core) -> View {
    let c = cfg().clone();
    let dir = gh_dir(core);
    let l = load_list(&dir);
    let checked = load_checked(&dir);
    let repos: Vec<RView> = l.repos.iter().map(|r| repo_view(&dir, &c, &checked, r)).collect();
    let mut sum = Sum::default();
    for r in repos.iter().filter(|r| !r.gone) {
        sum.repos += 1;
        if r.st == "ok" {
            sum.ok += 1;
        } else {
            sum.need += 1;
        }
        sum.files += r.files.iter().filter(|f| f.st == "ok" || f.st == "size").count() + r.older;
        sum.need_bytes += r.need_bytes;
    }
    sum.disk = repos.iter().map(|r| r.disk).sum();
    let main_dir = Path::new(&core.cfg.lock().unwrap().root).join("GitHub");
    View {
        on: c.on,
        signed: !c.token.is_empty() || !c.user.trim().is_empty(),
        has_token: !c.token.is_empty(),
        user: if l.login.is_empty() { c.user.clone() } else { l.login.clone() },
        dir: dir.to_string_lossy().to_string(),
        in_main: dir == main_dir,
        drive_ok: dir.is_dir() || l.repos.is_empty(),
        last_check: c.last_check.clone(),
        refreshing: refreshing().load(Ordering::SeqCst),
        settings: settings_json(&c),
        repos,
        sum,
        job: job_view(),
    }
}

#[tauri::command]
pub async fn gh_view(app: tauri::AppHandle) -> Result<View, String> {
    // folder sizes can take a moment on a big drive: not on the UI thread
    tokio::task::spawn_blocking(move || {
        let core = app.state::<Core>();
        view_of(&core)
    })
    .await
    .map_err(|e| e.to_string())
}

// ------------------------------------------------------------------ settings and account

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct SetIn {
    on: Option<bool>,
    dir: Option<String>,
    forks: Option<bool>,
    wiki: Option<bool>,
    rel: Option<String>,
    daily: Option<bool>,
    auto: Option<bool>,
    notify: Option<bool>,
}
#[tauri::command]
pub fn gh_set(s: SetIn) -> Result<(), String> {
    let mut c = cfg();
    if let Some(v) = s.on {
        c.on = v;
    }
    if let Some(v) = s.dir {
        c.dir = v.trim().to_string();
    }
    if let Some(v) = s.forks {
        c.forks = v;
    }
    if let Some(v) = s.wiki {
        c.wiki = v;
    }
    if let Some(v) = s.rel {
        if ["all", "3", "1", "none"].contains(&v.as_str()) {
            c.rel = v;
        }
    }
    if let Some(v) = s.daily {
        c.daily = v;
    }
    if let Some(v) = s.auto {
        c.auto = v;
    }
    if let Some(v) = s.notify {
        c.notify = v;
    }
    save(&c)
}

/// Connect with a token (private repositories too) or just a user name (public repositories).
#[tauri::command]
pub async fn gh_connect(app: tauri::AppHandle, core: tauri::State<'_, Core>, token: String, user: String) -> Result<String, String> {
    let token = token.trim().to_string();
    let user = user.trim().trim_start_matches('@').to_string();
    if token.is_empty() && user.is_empty() {
        return Err("Paste a token, or type your GitHub user name.".into());
    }
    if token.chars().any(|c| c.is_whitespace()) {
        return Err("That doesn't look like a token: it has spaces in it.".into());
    }
    let login = if !token.is_empty() {
        s(&api_get(&token, "/user").await?, "login")
    } else {
        let u = api_get("", &format!("/users/{user}")).await.map_err(|e| if e.contains("404") { format!("There's no GitHub user called {user}.") } else { e })?;
        s(&u, "login")
    };
    {
        let mut c = cfg();
        c.token = token;
        c.user = login.clone();
        c.on = true;
        save(&c)?;
    }
    core.log(format!("GitHub: connected as {login}"));
    let app2 = app.clone();
    tauri::async_runtime::spawn(async move {
        let core = app2.state::<Core>();
        if let Ok(s) = refresh(&app2, &core).await {
            if s.need > 0 && cfg().auto {
                let _ = start_job(&app2, None);
            }
        }
    });
    Ok(login)
}
#[tauri::command]
pub fn gh_disconnect(core: tauri::State<Core>) -> Result<(), String> {
    let mut c = cfg();
    c.token.clear();
    c.user.clear();
    save(&c)?;
    core.log("GitHub: disconnected (your backups stay)");
    Ok(())
}

// ------------------------------------------------------------------ backing up

#[derive(Default)]
struct Job {
    running: bool,
    repo: String,
    step: String,
    done: u64,
    total: u64,
    t0: Option<std::time::Instant>,
    base: u64,
    n: usize,
    of: usize,
    errors: Vec<String>,
    ended: String,
}
fn job() -> MutexGuard<'static, Job> {
    static J: OnceLock<Mutex<Job>> = OnceLock::new();
    J.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner())
}
fn stop_flag() -> &'static AtomicBool {
    static S: AtomicBool = AtomicBool::new(false);
    &S
}
fn job_view() -> JobView {
    let j = job();
    let speed = match j.t0 {
        Some(t) if t.elapsed().as_secs_f64() > 1.0 => ((j.done.saturating_sub(j.base)) as f64 / t.elapsed().as_secs_f64()) as u64,
        _ => 0,
    };
    JobView {
        running: j.running,
        stopping: j.running && stop_flag().load(Ordering::SeqCst),
        repo: j.repo.clone(),
        step: j.step.clone(),
        done: j.done,
        total: j.total,
        speed,
        n: j.n,
        of: j.of,
        errors: j.errors.clone(),
        ended: j.ended.clone(),
    }
}
fn set_step(app: &tauri::AppHandle, repo: &str, step: &str, done: u64, total: u64) {
    {
        let mut j = job();
        j.repo = repo.into();
        j.step = step.into();
        j.done = done;
        j.total = total;
        j.t0 = Some(std::time::Instant::now());
        j.base = done;
    }
    let _ = app.emit("gh-progress", job_view());
}

/// Copy (or bring up to date) one git repository into a bare repository. Blocking: run it on a worker thread.
/// Every branch and tag is fetched; nothing is ever removed, and every change of a branch is logged,
/// so even a force-push on GitHub leaves the old commits in your copy.
fn git_mirror(url: &str, dest: &Path, token: &str, head: &str) -> Result<bool, String> {
    let fresh = !dest.join("HEAD").exists();
    let repo = if fresh {
        std::fs::create_dir_all(dest).map_err(|e| e.to_string())?;
        let r = gix::init_bare(dest).map_err(|e| format!("Can't make the copy: {e}"))?;
        // keep every old position of every branch, for good
        let mut conf = std::fs::OpenOptions::new().append(true).open(dest.join("config")).map_err(|e| e.to_string())?;
        let _ = conf.write_all(b"[core]\n\tlogAllRefUpdates = always\n[gc]\n\treflogExpire = never\n\treflogExpireUnreachable = never\n\tpruneExpire = never\n");
        drop(r);
        gix::open(dest).map_err(|e| e.to_string())?
    } else {
        gix::open(dest).map_err(|e| format!("The copy in {} can't be opened: {e}", dest.display()))?
    };
    let remote = repo
        .remote_at(url)
        .map_err(|e| e.to_string())?
        .with_refspecs(["+refs/heads/*:refs/heads/*", "+refs/tags/*:refs/tags/*"], gix::remote::Direction::Fetch)
        .map_err(|e| e.to_string())?;
    let conn = remote.connect(gix::remote::Direction::Fetch).map_err(|e| format!("GitHub can't be reached: {e}"))?;
    let tok = token.to_string();
    let conn = conn.with_credentials(move |action| match action {
        gix::credentials::helper::Action::Get(ctx) if !tok.is_empty() => Ok(Some(gix::credentials::protocol::Outcome {
            credentials: gix::sec::identity::Credentials::UsernamePassword {
                username: "x-access-token".into(),
                password: tok.clone(),
                oauth_refresh_token: None,
            },
            next: ctx.into(),
        })),
        _ => Ok(None),
    });
    let out = conn
        .prepare_fetch(gix::progress::Discard, Default::default())
        .map_err(|e| nice_git_err(&e.to_string()))?
        .receive(gix::progress::Discard, stop_flag())
        .map_err(|e| nice_git_err(&e.to_string()))?;
    let changed = matches!(out.status, gix::remote::fetch::Status::Change { .. });
    // HEAD points at GitHub's main branch, so `git clone repo.git` gives the right files
    if !head.is_empty() && dest.join("refs").join("heads").join(head).exists() || packed_has(dest, head) {
        let _ = std::fs::write(dest.join("HEAD"), format!("ref: refs/heads/{head}\n"));
    }
    Ok(changed || fresh)
}
fn packed_has(dest: &Path, head: &str) -> bool {
    !head.is_empty() && std::fs::read_to_string(dest.join("packed-refs")).map(|t| t.lines().any(|l| l.ends_with(&format!(" refs/heads/{head}")))).unwrap_or(false)
}
fn nice_git_err(e: &str) -> String {
    if e.contains("were not accepted") {
        "GitHub gives no access to this repository with your token: it may be gone, or the token can't read it.".into()
    } else if e.contains("401") || e.contains("No credentials") {
        "GitHub wants a login for this repository: connect with a token in GitHub › Settings.".into()
    } else if e.contains("403") {
        "The token has no access to this repository (Contents: Read-only is needed).".into()
    } else if e.contains("404") || e.contains("not found") {
        "Not found on GitHub.".into()
    } else if e.contains("nterrupt") {
        "Stopped.".into()
    } else {
        format!("Copying went wrong: {e}")
    }
}

async fn download_asset(app: &tauri::AppHandle, token: &str, full: &str, a: &Asset, path: &Path, n_label: &str) -> Result<String, String> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    let part = part_of(path);
    let mut have = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
    if have > a.size {
        let _ = std::fs::remove_file(&part);
        have = 0;
    }
    let (url, private) = if !token.is_empty() && !a.api_url.is_empty() { (a.api_url.clone(), true) } else { (a.dl_url.clone(), false) };
    let mut rq = dl_client().get(&url);
    if private {
        // GitHub sends the file from elsewhere; the token is not sent along there
        rq = rq.bearer_auth(token).header("Accept", "application/octet-stream");
    }
    if have > 0 {
        rq = rq.header("Range", format!("bytes={have}-"));
    }
    let r = rq.send().await.map_err(|e| format!("{}: GitHub can't be reached: {e}", a.name))?;
    let st = r.status().as_u16();
    if !(200..300).contains(&st) {
        return Err(format!("{}: GitHub answered {st}", a.name));
    }
    let mut hasher = Sha256::new();
    let mut f = if st == 206 && have > 0 {
        // the piece already there goes into the checksum first
        let mut old = std::fs::File::open(&part).map_err(|e| e.to_string())?;
        let mut buf = vec![0u8; 1 << 20];
        loop {
            let n = old.read(&mut buf).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
        }
        std::fs::OpenOptions::new().append(true).open(&part).map_err(|e| e.to_string())?
    } else {
        have = 0;
        std::fs::File::create(&part).map_err(|e| format!("{}: can't write to the drive: {e}", a.name))?
    };
    set_step(app, full, &format!("{n_label}{}", a.name), have, a.size);
    let mut done = have;
    let mut last = std::time::Instant::now();
    let mut stream = r.bytes_stream();
    while let Some(chunk) = stream.next().await {
        if stop_flag().load(Ordering::SeqCst) {
            return Err("Stopped.".into());
        }
        let chunk = chunk.map_err(|e| format!("{}: the download broke off ({e}). Back up all goes on from here.", a.name))?;
        f.write_all(&chunk).map_err(|e| format!("{}: can't write to the drive: {e}", a.name))?;
        hasher.update(&chunk);
        done += chunk.len() as u64;
        if last.elapsed().as_millis() > 400 {
            last = std::time::Instant::now();
            job().done = done;
            let _ = app.emit("gh-progress", job_view());
        }
    }
    f.flush().map_err(|e| e.to_string())?;
    drop(f);
    let sha = hex::encode(hasher.finalize());
    if done != a.size {
        return Err(format!("{}: {} of {} bytes came in. Back up all tries again.", a.name, done, a.size));
    }
    if !a.sha256.is_empty() && sha != a.sha256 {
        let _ = std::fs::remove_file(&part);
        return Err(format!("{}: the checksum doesn't match GitHub's. The file was not kept; Back up all downloads it again.", a.name));
    }
    std::fs::rename(&part, path).map_err(|e| e.to_string())?;
    Ok(sha)
}

/// One repository: code, wiki, release files.
async fn backup_repo(app: &tauri::AppHandle, dir: &Path, c: &GhCfg, r: &Repo) -> Result<(), String> {
    let rd = repo_dir(dir, r);
    std::fs::create_dir_all(&rd).map_err(|e| format!("The folder can't be made: {e}"))?;
    let token = c.token.clone();
    // the code
    let has_code = rd.join("repo.git").join("HEAD").exists();
    if !has_code || r.got_pushed != r.pushed || r.got_at.is_empty() {
        set_step(app, &r.full, "Copying the code and its history", 0, 0);
        let url = format!("{}/{}.git", git_base(), r.full);
        let (dest, tok, head) = (rd.join("repo.git"), token.clone(), r.branch.clone());
        tokio::task::spawn_blocking(move || git_mirror(&url, &dest, &tok, &head)).await.map_err(|e| e.to_string())??;
        let pushed = r.pushed.clone();
        update_repo(dir, &r.full, |x| {
            x.got_pushed = pushed;
            x.got_at = store::now();
            x.err.clear();
        });
    }
    if stop_flag().load(Ordering::SeqCst) {
        return Err("Stopped.".into());
    }
    // the wiki: GitHub has no way to ask if there is one, other than trying. A wiki that fails doesn't stop the rest.
    let mut errs = vec![];
    if c.wiki && r.has_wiki && r.wiki_st != "none" {
        set_step(app, &r.full, "Copying the wiki", 0, 0);
        let url = format!("{}/{}.wiki.git", git_base(), r.full);
        let (dest, tok) = (rd.join("wiki.git"), token.clone());
        let had = dest.join("HEAD").exists() && r.wiki_st == "ok";
        let res = tokio::task::spawn_blocking(move || git_mirror(&url, &dest, &tok, "master")).await.map_err(|e| e.to_string())?;
        let st = match res {
            Ok(_) => "ok",
            Err(e) => {
                if !had {
                    let _ = std::fs::remove_dir_all(rd.join("wiki.git"));
                }
                // GitHub answers "who are you?" or "not found" when the wiki was never filled in
                if e.contains("Not found") || e.contains("login") || e.contains("access") {
                    if had { "ok" } else { "none" }
                } else {
                    errs.push(format!("Wiki: {e}"));
                    if had { "ok" } else { "" }
                }
            }
        };
        update_repo(dir, &r.full, |x| x.wiki_st = st.into());
    }
    // the release files
    let checked = load_checked(dir);
    let todo: Vec<(&Rel, &Asset)> = wanted(r, &c.rel)
        .iter()
        .flat_map(|rel| rel.assets.iter().map(move |a| (rel, a)))
        .filter(|(rel, a)| {
            let f = file_view(dir, &checked, r, rel, a);
            f.st != "ok" && f.st != "size"
        })
        .collect();
    let total = todo.len();
    for (i, (rel, a)) in todo.into_iter().enumerate() {
        if stop_flag().load(Ordering::SeqCst) {
            return Err("Stopped.".into());
        }
        let relp = asset_rel(r, rel, a);
        let path = dir.join(&relp);
        if path.exists() {
            // GitHub has another file under this name now: keep yours next to it
            let keep = path.with_file_name(format!("{}.old-{}", path.file_name().unwrap().to_string_lossy(), chrono::Local::now().format("%Y%m%d-%H%M")));
            let _ = std::fs::rename(&path, keep);
        }
        let label = if total > 1 { format!("File {} of {}: ", i + 1, total) } else { String::new() };
        match download_asset(app, &token, &r.full, a, &path, &label).await {
            Ok(sha) => put_checked(dir, &relp, Checked { size: a.size, mtime: mtime(&path), sha256: sha }),
            Err(e) if e == "Stopped." => return Err(e),
            // one file that fails doesn't stop the others
            Err(e) => errs.push(e),
        }
    }
    if !errs.is_empty() {
        return Err(errs.join(" · "));
    }
    if !r.err.is_empty() {
        update_repo(dir, &r.full, |x| x.err.clear());
    }
    Ok(())
}

fn start_job(app: &tauri::AppHandle, only: Option<Vec<String>>) -> Result<(), String> {
    {
        let mut j = job();
        if j.running {
            return Err("A backup is already running.".into());
        }
        *j = Job { running: true, ..Default::default() };
    }
    stop_flag().store(false, Ordering::SeqCst);
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let core = app.state::<Core>();
        let dir = gh_dir(&core);
        if std::fs::create_dir_all(&dir).is_ok() {
            write_readme(&dir);
        }
        let c = cfg().clone();
        let v = view_of(&core);
        let list = load_list(&dir);
        let todo: Vec<Repo> = list
            .repos
            .into_iter()
            .filter(|r| !r.gone)
            .filter(|r| match &only {
                Some(o) => o.contains(&r.full),
                None => v.repos.iter().any(|x| x.full == r.full && x.st != "ok"),
            })
            .collect();
        job().of = todo.len();
        let mut errors = vec![];
        let mut ok = 0;
        for (i, r) in todo.iter().enumerate() {
            if stop_flag().load(Ordering::SeqCst) {
                break;
            }
            job().n = i + 1;
            match backup_repo(&app, &dir, &c, r).await {
                Ok(()) => ok += 1,
                Err(e) => {
                    if e != "Stopped." {
                        let msg = e.clone();
                        update_repo(&dir, &r.full, |x| x.err = msg);
                        errors.push(format!("{}: {e}", r.full));
                    }
                }
            }
            job().errors = errors.clone();
            let _ = app.emit("gh-changed", ());
        }
        let stopped = stop_flag().load(Ordering::SeqCst);
        core.log(format!(
            "GitHub: {} of {} repositories backed up{}{}",
            ok,
            todo.len(),
            if errors.is_empty() { String::new() } else { format!(", {} with a problem", errors.len()) },
            if stopped { " (stopped)" } else { "" }
        ));
        {
            let mut j = job();
            j.running = false;
            j.ended = store::now();
            j.step.clear();
            j.repo.clear();
        }
        stop_flag().store(false, Ordering::SeqCst);
        let _ = app.emit("gh-progress", job_view());
        let _ = app.emit("gh-changed", ());
    });
    Ok(())
}

#[tauri::command]
pub fn gh_backup(app: tauri::AppHandle, repos: Option<Vec<String>>) -> Result<(), String> {
    start_job(&app, repos)
}
#[tauri::command]
pub fn gh_stop() {
    if job().running {
        stop_flag().store(true, Ordering::SeqCst);
    }
}

/// Check files now: read every release file again and compare it with GitHub's checksum.
#[tauri::command]
pub async fn gh_check(app: tauri::AppHandle, core: tauri::State<'_, Core>, repos: Option<Vec<String>>) -> Result<usize, String> {
    let dir = gh_dir(&core);
    let c = cfg().clone();
    let list = load_list(&dir);
    let mut files = vec![];
    for r in list.repos.iter().filter(|r| repos.as_ref().map(|o| o.contains(&r.full)).unwrap_or(true)) {
        for rel in wanted(r, &c.rel) {
            for a in &rel.assets {
                let relp = asset_rel(r, rel, a);
                if dir.join(&relp).is_file() {
                    files.push((r.full.clone(), relp, a.name.clone()));
                }
            }
        }
    }
    let n = files.len();
    for (i, (full, relp, name)) in files.into_iter().enumerate() {
        let p = dir.join(&relp);
        let size = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
        let _ = app.emit("gh-check", serde_json::json!({"at": i + 1, "of": n, "repo": full, "file": name}));
        let p2 = p.clone();
        let sha = tokio::task::spawn_blocking(move || -> Result<String, String> {
            let mut f = std::fs::File::open(&p2).map_err(|e| e.to_string())?;
            let mut h = Sha256::new();
            let mut buf = vec![0u8; 1 << 20];
            loop {
                let n = f.read(&mut buf).map_err(|e| e.to_string())?;
                if n == 0 {
                    break;
                }
                h.update(&buf[..n]);
            }
            Ok(hex::encode(h.finalize()))
        })
        .await
        .map_err(|e| e.to_string())??;
        put_checked(&dir, &relp, Checked { size, mtime: mtime(&p), sha256: sha });
    }
    let _ = app.emit("gh-check", serde_json::json!({"end": true}));
    let _ = app.emit("gh-changed", ());
    Ok(n)
}

/// A small note in the folder: how to get your files back out of a copy.
fn write_readme(dir: &Path) {
    let p = dir.join("HOW-TO-RESTORE.txt");
    if p.exists() {
        return;
    }
    let _ = std::fs::write(
        p,
        "GitHub backups made by Emu Vault\n\
         ================================\n\n\
         Each repository has its own folder: <owner>/<repository>/\n\n\
         repo.git      the full repository: every branch, tag and commit.\n\
         \x20             To get the files back:   git clone repo.git my-project\n\
         \x20             To put it back on GitHub: cd repo.git && git push --mirror https://github.com/<you>/<new-repo>.git\n\
         wiki.git      the wiki, the same way.\n\
         releases/     the files of each release (ISOs, installers, …), one folder per tag.\n\n\
         _emuvault/ holds Emu Vault's own list and checks. Nothing here is removed when it's removed on GitHub.\n",
    );
}

// ------------------------------------------------------------------ in the background

pub fn start(app: tauri::AppHandle) {
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(40)).await;
        loop {
            let (on, signed, daily, auto, notify, last) = {
                let c = cfg();
                (c.on, !c.token.is_empty() || !c.user.is_empty(), c.daily, c.auto, c.notify, c.last_check_ts)
            };
            if on && signed && daily && now_ts() - last > 24 * 3600 {
                let core = app.state::<Core>();
                let dir = gh_dir(&core);
                if dir.parent().map(|p| p.exists()).unwrap_or(false) {
                    if let Ok(s) = refresh(&app, &core).await {
                        if s.need > 0 {
                            if auto {
                                let _ = start_job(&app, None);
                            } else if notify {
                                use tauri_plugin_notification::NotificationExt;
                                let _ = app
                                    .notification()
                                    .builder()
                                    .title("GitHub")
                                    .body(format!("{} repositor{} not backed up yet", s.need, if s.need == 1 { "y is" } else { "ies are" }))
                                    .show();
                            }
                        }
                    }
                }
            }
            tokio::time::sleep(std::time::Duration::from_secs(3600)).await;
        }
    });
}

/// The module's own test in the real app (only when EMUVAULT_GH_SELFTEST is set).
#[tauri::command]
pub fn gh_selftest_path() -> String {
    std::env::var("EMUVAULT_GH_SELFTEST").unwrap_or_default()
}
#[tauri::command]
pub fn gh_selftest_user() -> String {
    std::env::var("EMUVAULT_GH_SELFTEST_USER").unwrap_or_default()
}
