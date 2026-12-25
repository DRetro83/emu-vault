// GitHub backups — a separate module.
// To take it out: delete github.js and github.css and their two lines in index.html (and github.rs on the Rust side).
// Loaded BEFORE preview.js so the tabs exist when preview binds them. Errors stay inside this file.
(() => {
try {
const $ = s => document.querySelector(s);
const esc = s => String(s ?? "").replace(/[&<>"]/g, c => ({"&":"&amp;","<":"&lt;",">":"&gt;",'"':"&quot;"}[c]));
const T = window.__TAURI__;
const inv = (c, a) => T.core.invoke(c, a);
const errMsg = e => String(e && e.message || e);
const gb = b => { const mb = b / 1048576; return mb >= 1048576 ? (mb / 1048576).toFixed(2) + " TB" : mb >= 1024 ? (mb / 1024).toFixed(1) + " GB" : mb >= 1 ? Math.round(mb) + " MB" : b > 0 ? Math.max(1, Math.round(b / 1024)) + " KB" : "0 MB"; };
const say = m => { if (typeof window.toast === "function") window.toast(m); else { const t = $("#toast"); if (t) { t.textContent = m; t.hidden = false; setTimeout(() => t.hidden = true, 2800); } } };
const plural = (n, one, more) => `${n} ${n === 1 ? one : more}`;

// ---------- sidebar + views ----------
const nav = $("nav.tabs");
if (!nav) return;
const ico = {
  repo: '<path d="M6 3v12"/><circle cx="6" cy="18" r="2.5"/><circle cx="18" cy="6" r="2.5"/><path d="M18 8.5c0 6-12 3-12 7"/>',
  set: '<circle cx="12" cy="12" r="3"/><path d="M12 3v2.5M12 18.5V21M3 12h2.5M18.5 12H21M5.6 5.6l1.8 1.8M16.6 16.6l1.8 1.8M5.6 18.4l1.8-1.8M16.6 7.4l1.8-1.8"/>',
};
const tab = (k, lb, ic, hide) => `<button class="tab gh-tab" role="tab" data-tab="${k}" aria-selected="false"${hide ? " hidden" : ""}><svg viewBox="0 0 24 24" aria-hidden="true">${ic}</svg><span class="lb">${lb}</span><span class="n" id="n-${k}"></span></button>`;
nav.insertAdjacentHTML("beforeend", `<div class="rbar side-sec gh-sec" role="presentation"><span>GITHUB</span></div>` + tab("ghrepo", "Repositories", ico.repo, true) + tab("ghset", "Settings", ico.set));
const main = $("main.app"), logEl = main.querySelector("details.log");
["ghrepo", "ghset"].forEach(k => { const s = document.createElement("section"); s.id = "view-" + k; s.className = "view gh"; s.hidden = true; main.insertBefore(s, logEl); });
// the title shows where you are: ~/github/repositories (after the other modules set theirs)
document.querySelectorAll(".gh-tab").forEach(t => t.addEventListener("click", () => setTimeout(() => { const pt = $("#ptitle"); if (pt) pt.textContent = "github/" + t.querySelector(".lb").textContent.toLowerCase(); }, 20)));
if (!T) { ["ghrepo", "ghset"].forEach(k => $("#view-" + k).innerHTML = `<p class="hint">GitHub backups work in the Emu Vault app.</p>`); return; }

// ---------- state ----------
let V = null;
const U = {filter: "all", q: "", open: null, refresh: null, check: null, err: "", busy: false};
const ST = {ok: ["ok", "Backed up"], new: ["info", "Not backed up yet"], upd: ["warn", "New commits"], rel: ["warn", "Files missing"], bad: ["bad", "Damaged file"], err: ["bad", "Problem"], gone: ["plat", "Gone from GitHub"]};
const FST = {ok: ["ok", "Checksum matches"], size: ["ok", "Present"], miss: ["info", "Not downloaded"], part: ["warn", "Partly downloaded"], bad: ["bad", "Checksum doesn't match"], changed: ["warn", "Changed on GitHub"]};
const repos = () => V ? V.repos : [];
const need = () => repos().filter(r => r.st !== "ok" && r.st !== "gone");
const visible = k => { const v = $("#view-" + k); return v && !v.hidden; };

async function load() {
  try { V = await inv("gh_view"); U.err = ""; } catch (e) { U.err = errMsg(e); }
  render();
}

// ---------- pieces ----------
const icon = r => `<span class="gh-ic${r.fork ? " fork" : ""}" aria-hidden="true">${r.fork ? "⑂" : "{ }"}</span>`;
function offHTML() {
  return `<div class="gog-wrap"><div class="form set-sec"><h2>GitHub backups are off</h2><p class="hint">Connect your GitHub account in GitHub › Settings. Every repository is then copied to your drive, with its whole history and the files of its releases.</p><button class="btn primary" data-ghtab="ghset" style="align-self:flex-start">Open GitHub Settings</button></div></div>`;
}
function jobHTML() {
  const j = V.job;
  if (U.check) return `<div class="gog-paused gh-job" role="status"><b>Checking files ${U.check.at} of ${U.check.of}</b><span class="mono">${esc(U.check.repo)} · ${esc(U.check.file)}</span></div>`;
  if (U.refresh) return `<div class="gog-paused gh-job" role="status"><b>Updating the list…</b><span>${U.refresh.of ? `Releases of ${esc(U.refresh.repo)} (${U.refresh.at} of ${U.refresh.of})` : "Asking GitHub for your repositories"}</span></div>`;
  if (!j.running) return "";
  const pct = j.total ? Math.min(100, Math.round(j.done / j.total * 100)) : 0;
  return `<div class="gog-paused gh-job" role="status"><b>${j.stopping ? "Stopping…" : `Backing up ${j.n} of ${j.of}: ${esc(j.repo)}`}</b>
    <span>${esc(j.step)}${j.total ? ` · ${gb(j.done)} of ${gb(j.total)}${j.speed ? ` · ${gb(j.speed)}/s` : ""}` : ""}</span>
    ${j.total ? `<span class="gog-prog gh-prog"><i style="width:${pct}%"></i></span>` : ""}</div>`;
}
function bannerHTML() {
  if (!V.drive_ok) return `<div class="gog-paused gog-gone" role="alert"><b>The GitHub folder is not there</b><span><span class="mono">${esc(V.dir)}</span> cannot be found. Is the drive unplugged? Plug it in, or pick another folder in GitHub › Settings.</span></div>`;
  const all = repos().filter(r => !r.gone), n = need();
  if (!all.length) return "";
  const when = V.last_check ? `Checked ${esc(V.last_check)}.` : "";
  if (!n.length) return `<div class="gog-found"><b>All ${plural(all.length, "repository is", "repositories are")} backed up</b><span>Code, history${V.settings.rel !== "none" ? " and release files" : ""}. ${when}${V.settings.daily ? " GitHub is checked again once a day while Emu Vault runs." : ""}</span></div>`;
  const bad = n.filter(r => r.st === "bad" || r.st === "err").length;
  return `<div class="gog-paused${bad ? " gog-gone" : ""}"><b>${all.length - n.length} of ${plural(all.length, "repository is", "repositories are")} backed up</b><span>${n.length} still to do${V.sum.need_bytes ? ` · ${gb(V.sum.need_bytes)} of release files` : ""}. ${when}${V.job.running ? "" : ` <button class="btn small primary" id="gh-all">Back up all</button>`}</span></div>`;
}

// ---------- Repositories ----------
function repoHTML() {
  if (!V.on || !V.signed) return offHTML();
  const all = repos();
  const live = all.filter(r => !r.gone);
  const c = {all: live.length, need: need().length, priv: live.filter(r => r.private).length, rel: live.filter(r => r.rels).length, forks: live.filter(r => r.fork).length, gone: all.length - live.length};
  const f = U.filter, q = U.q.toLowerCase();
  const rows = all.filter(r => (f === "all" ? !r.gone : f === "need" ? r.st !== "ok" && !r.gone : f === "priv" ? r.private && !r.gone : f === "rel" ? r.rels && !r.gone : f === "forks" ? r.fork && !r.gone : f === "gone" ? r.gone : true) && (!q || r.full.toLowerCase().includes(q)));
  const chip = (k, l) => c[k] || k === "all" ? `<button class="chip" data-ghf="${k}" aria-pressed="${f === k}">${l} <span class="mono">${c[k]}</span></button>` : "";
  const busy = V.job.running || U.refresh || U.check || V.refreshing;
  return `<div class="gog-wrap">${U.err ? `<p class="gog-err">${esc(U.err)}</p>` : ""}
  ${bannerHTML()}${jobHTML()}
  ${!all.length ? `<div class="form set-sec"><h2>No list yet</h2><p class="hint">Press Update list to read the repositories of ${esc(V.user || "your account")}.</p><button class="btn primary" data-ghrefresh style="align-self:flex-start" ${busy ? "disabled" : ""}>Update list</button></div>` : `
  <div class="gog-sum">
    <div><b class="mono">${c.all}</b><span>repositories on GitHub</span></div>
    <div><b class="mono">${c.all - c.need}</b><span>backed up and current</span></div>
    <div><b class="mono">${V.sum.files}</b><span>release files kept</span></div>
    <div><b class="mono">${gb(V.sum.disk)}</b><span>in <span class="mono">${esc(V.dir)}</span></span></div>
  </div>
  <div class="gog-top gog-top2"><div class="gog-topr">
    ${V.job.running ? `<button class="btn" id="gh-stop" ${V.job.stopping ? "disabled" : ""}>Stop</button>` : `<button class="btn primary" id="gh-all" ${busy || !c.need ? "disabled" : ""}>Back up all${c.need ? ` (${c.need})` : ""}</button>`}
    <button class="btn" data-ghrefresh ${busy ? "disabled" : ""}>Update list</button>
    <button class="btn" id="gh-check" ${busy ? "disabled" : ""}>Check files now</button>
    <button class="btn" data-ghopen="${esc(V.dir)}">Open folder</button>
  </div><p class="hint">Back up all fetches new commits, branches and tags, and downloads the release files that are missing. Nothing in your copy is ever removed because it was removed on GitHub.${V.job.ended && !V.job.running ? ` Last backup ${esc(V.job.ended)}${V.job.errors.length ? `, ${plural(V.job.errors.length, "problem", "problems")} (see the repositories marked Problem)` : ""}.` : ""}</p></div>
  <div class="filters">
    ${all.length > 8 ? `<input class="search" id="gh-q" type="search" placeholder="Search your repositories" aria-label="Search your repositories" value="${esc(U.q)}">` : ""}
    <div class="chips">${chip("all", "All")}${chip("need", "Needs backup")}${chip("priv", "Private")}${chip("rel", "With releases")}${chip("forks", "Forks")}${chip("gone", "Gone from GitHub")}</div>
  </div>
  ${!rows.length ? `<p class="hint">Nothing here.</p>` : `<div class="gog-list" role="list">${rows.map(rowHTML).join("")}</div>`}`}
  </div>`;
}
function rowHTML(r) {
  const [cls, lb] = ST[r.st] || ST.ok, open = U.open === r.full;
  const meta = [r.private ? `<span class="pill plat">Private</span>` : `<span class="pill plat">Public</span>`, r.fork ? `<span class="pill plat">Fork</span>` : "", r.archived ? `<span class="pill plat">Archived</span>` : ""].join("");
  const btn = r.st !== "ok" && r.st !== "gone" && !V.job.running ? `<button class="btn small primary" data-ghdo="${esc(r.full)}">${r.st === "new" ? "Back up" : r.st === "bad" ? "Download again" : r.st === "err" ? "Try again" : "Back up"}</button>` : `<button class="btn small" data-ghfold="${esc(r.full)}">Files</button>`;
  return `<div class="gog-row${open ? " open" : ""}" role="listitem">
    <button class="gog-head" data-ghfold="${esc(r.full)}" aria-expanded="${open}">${icon(r)}
      <span class="gog-t"><b>${esc(r.owner === V.user ? r.name : r.full)}</b><span class="gog-meta">${meta} · ${r.pushed ? `last push ${esc(r.pushed)}` : "empty"} · ${r.rels ? plural(r.rels, "release", "releases") : "no releases"}${r.disk ? ` · ${gb(r.disk)}` : ""}</span></span>
      <span class="pill ${cls}">${lb}</span></button>
    <span class="gog-act">${btn}</span>
    ${open ? detHTML(r) : ""}
  </div>`;
}
function detHTML(r) {
  const code = r.code === "ok" ? `<span class="pill ok">Current</span>` : r.code === "upd" ? `<span class="pill warn">New commits</span>` : `<span class="pill info">Not copied yet</span>`;
  const wiki = r.wiki === "ok" ? `<tr><td>Wiki</td><td class="mono">wiki.git</td><td class="num"></td><td><span class="pill ok">Copied</span></td></tr>` : r.wiki === "new" ? `<tr><td>Wiki</td><td class="mono">wiki.git</td><td class="num"></td><td><span class="pill info">Not copied yet</span></td></tr>` : "";
  const files = r.files.map(f => { const [c, l] = FST[f.st] || FST.miss; return `<tr><td class="mono">${esc(f.name)}</td><td>Release ${esc(f.tag)}</td><td class="num mono">${gb(f.size)}</td><td><span class="pill ${c}">${f.st === "part" ? `${Math.round(f.disk / Math.max(1, f.size) * 100)}% downloaded` : l}</span></td></tr>`; }).join("");
  return `<div class="gog-det">
    ${r.err ? `<p class="gog-err">${esc(r.err)}</p>` : ""}
    ${r.gone ? `<p class="hint">This repository is not in your GitHub list anymore (removed, renamed, or a fork you don't follow now). Your copy stays here.</p>` : ""}
    <table class="gog-files"><thead><tr><th>What</th><th>Detail</th><th class="num">Size</th><th>Check</th></tr></thead><tbody>
      <tr><td>Code + history</td><td class="mono">${esc(r.branch || "–")} · all branches and tags</td><td class="num"></td><td>${code}</td></tr>
      ${wiki}${files}
      ${r.older ? `<tr><td>${plural(r.older, "older file", "older files")}</td><td>releases you no longer keep (Settings)</td><td class="num"></td><td><span class="pill plat">Kept</span></td></tr>` : ""}
    </tbody></table>
    <p class="hint">${r.files.some(f => f.st === "size") ? "Present = the size matches. Check files now compares it with GitHub's checksum. " : ""}Folder: <span class="mono">${esc(r.folder)}/</span>${r.got_at ? ` · last copy ${esc(r.got_at)}` : ""}</p>
    <div class="row-btns">${r.st !== "ok" && r.st !== "gone" && !V.job.running ? `<button class="btn small primary" data-ghdo="${esc(r.full)}">Back up now</button>` : ""}<button class="btn small" data-ghopen="${esc(r.folder)}">Open folder</button>${r.url ? `<button class="btn small" data-ghurl="${esc(r.url)}">Open on GitHub</button>` : ""}${r.files.length ? `<button class="btn small" data-ghcheck1="${esc(r.full)}">Check files now</button>` : ""}</div>
  </div>`;
}

// ---------- Settings ----------
function setHTML() {
  if (!V) return `<p class="hint">${esc(U.err || "Loading…")}</p>`;
  const s = V.settings, seg = (k, opts) => `<div class="seg" role="group">${opts.map(([v, l]) => `<button data-ghseg="${k}" data-v="${v}" aria-pressed="${s[k] === v}">${l}</button>`).join("")}</div>`;
  const ck = (k, l, hint) => `<label class="inline"><input type="checkbox" data-ghck="${k}" ${s[k] ? "checked" : ""}> ${l}</label>${hint ? `<p class="hint">${hint}</p>` : ""}`;
  const acc = V.signed ? `<div class="gog-acc"><span class="gog-av">${esc((V.user || "?")[0].toUpperCase())}</span><div><b>${esc(V.user)}</b><p class="hint">${V.has_token ? "Connected with a token: your private repositories too. The token is kept on this PC only, and can only read." : "Only your public repositories (no token). Add a token below for the private ones too."}</p></div><button class="btn small" id="gh-out">Disconnect</button></div>` : "";
  return `<div class="gog-wrap">
    <div class="form set-sec">
      <h2>GitHub account</h2>${acc}
      <details class="gog-man" ${V.signed ? "" : "open"}><summary>${V.signed ? (V.has_token ? "Use another token" : "Add a token (for private repositories)") : "Connect"}</summary>
        <ol class="gog-steps">
          <li>On GitHub open <b>Settings › Developer settings › Personal access tokens › Fine-grained tokens</b> and press <b>Generate new token</b>. <button class="linkbtn" data-ghurl="https://github.com/settings/personal-access-tokens/new">Open that page</button></li>
          <li>Give it a name (Emu Vault) and an expiration you like. Repository access: <b>All repositories</b>. Permissions › Repository: <b>Contents: Read-only</b>. Nothing else.</li>
          <li>Press Generate, copy the token and paste it here.<div class="gog-path"><input type="password" id="gh-token" placeholder="github_pat_…" autocomplete="off" aria-label="GitHub token"><button class="btn primary" id="gh-in">Connect</button></div></li>
        </ol>
        <p class="hint">No token? Type your GitHub user name to back up only your public repositories.</p>
        <div class="gog-path"><input type="text" id="gh-user" placeholder="GitHub user name" value="${V.has_token ? "" : esc(V.user)}" aria-label="GitHub user name"><button class="btn" id="gh-in-user">Use public repositories</button></div>
      </details>
    </div>
    <div class="form set-sec">
      <h2>Folder</h2>
      <p class="hint">Each repository gets its own folder: <span class="mono">repo.git</span> (a full copy with all history), a <span class="mono">releases/</span> folder and, if there is one, <span class="mono">wiki.git</span>. HOW-TO-RESTORE.txt in the folder tells how to get your files back out.</p>
      <div class="gog-path"><input type="text" id="gh-dir" value="${esc(V.dir)}" readonly aria-label="GitHub folder"><button class="btn small" id="gh-pick">Choose…</button>${V.in_main ? "" : `<button class="btn small" id="gh-dirreset">Back to the vault</button>`}<button class="btn small" data-ghopen="${esc(V.dir)}">Open</button></div>
    </div>
    <div class="form set-sec">
      <h2>What to back up</h2>
      <label class="inline"><input type="checkbox" checked disabled> Code, all branches and tags, the whole history (always)</label>
      ${ck("forks", "My forks of other people's projects too")}
      ${ck("wiki", "Wiki pages (when a repository has them)")}
      <span class="lbl">Release files (ISOs, .sh, .deb, .exe …)</span>
      ${seg("rel", [["all", "All releases"], ["3", "Latest 3"], ["1", "Latest only"], ["none", "None"]])}
      <p class="hint">Files you already have from older releases stay on your drive.</p>
    </div>
    <div class="form set-sec">
      <h2>Keep an eye on it</h2>
      ${ck("daily", "Check GitHub once a day while Emu Vault runs")}
      ${ck("auto", "Back up new commits and releases by itself", "Otherwise you get a notification and press Back up all yourself.")}
      ${ck("notify", "Show it on Home")}
    </div>
    ${V.on ? `<div class="form set-sec"><h2>Turn off</h2><p class="hint">Stops checking GitHub. Your copies stay on the drive.</p><button class="btn small" id="gh-off" style="align-self:flex-start">Turn GitHub backups off</button></div>` : V.signed ? `<button class="btn primary" id="gh-on" style="align-self:flex-start">Turn GitHub backups on</button>` : ""}
  </div>`;
}

// ---------- Home ----------
function homeItem() {
  if (!V || !V.on || !V.signed || !V.settings.notify) return null;
  const live = repos().filter(r => !r.gone), n = need();
  if (!live.length) return null;
  if (V.job.running) return {k: "info", icon: "⇣", t: `GitHub: backing up ${V.job.n} of ${V.job.of}`, s: V.job.repo, go: "ghrepo", btn: "Show"};
  if (!n.length) return {k: "ok", icon: "✓", t: `GitHub: all ${plural(live.length, "repository", "repositories")} backed up`, s: V.last_check ? `checked ${V.last_check}` : "", go: "ghrepo"};
  return {k: "warn", icon: "⇣", t: `GitHub: ${n.length} of ${plural(live.length, "repository", "repositories")} not backed up`, s: `${V.sum.need_bytes ? gb(V.sum.need_bytes) + " · " : ""}list updated ${V.last_check || "never"}`, go: "ghrepo", btn: "Back up"};
}

// ---------- render ----------
function render() {
  const sv = $("#view-ghset"); if (visible("ghset") || !sv.innerHTML) keepFocus(() => sv.innerHTML = setHTML());
  if (!V) return;
  if (visible("ghrepo") || !$("#view-ghrepo").innerHTML) keepFocus(() => $("#view-ghrepo").innerHTML = repoHTML());
  $('.tab[data-tab="ghrepo"]').hidden = !(V.on && V.signed);
  const live = repos().filter(r => !r.gone).length, n = need().length;
  $("#n-ghrepo").textContent = V.job.running ? "↓ " + V.job.n + "/" + V.job.of : live ? `${live - n}/${live}` : "";
  $("#n-ghrepo").classList.toggle("quiet", !n);
}
function renderAll() { const a = $("#view-ghrepo"), b = $("#view-ghset"); if (V) a.innerHTML = repoHTML(); b.innerHTML = setHTML(); render(); }
function keepFocus(f) {
  const a = document.activeElement, id = a && a.id, pos = a && a.selectionStart;
  f();
  if (id) { const e = document.getElementById(id); if (e && e !== document.activeElement) { e.focus(); try { if (pos != null) e.setSelectionRange(pos, pos); } catch (x) {} } }
}
let rq = 0;
function renderSoon() { if (rq) return; rq = setTimeout(() => { rq = 0; render(); }, 250); }

// ---------- actions ----------
async function act(f, okMsg) { try { const r = await f(); if (okMsg) say(typeof okMsg === "function" ? okMsg(r) : okMsg); } catch (e) { say(errMsg(e)); } await load(); }
async function set(s) { await act(() => inv("gh_set", {s})); }
async function refresh() {
  U.refresh = {at: 0, of: 0}; renderAll();
  try { const r = await inv("gh_refresh"); say(`GitHub list updated: ${plural(r.repos, "repository", "repositories")}, ${r.need} to back up${r.errors.length ? `, ${plural(r.errors.length, "problem", "problems")}` : ""}`); }
  catch (e) { say(errMsg(e)); }
  U.refresh = null; await load();
}
async function connect(token, user) {
  if (U.busy) return; U.busy = true;
  try { const who = await inv("gh_connect", {token, user}); say(`Connected to GitHub as ${who}. Reading your repositories…`); U.refresh = {at: 0, of: 0}; }
  catch (e) { say(errMsg(e)); }
  U.busy = false; await load();
  if (V && V.on && V.signed) go("ghrepo");
}
function go(k) { const t = document.querySelector(`.tab[data-tab="${k}"]`); if (t) t.click(); }

document.addEventListener("click", async e => {
  const t = e.target.closest && e.target.closest("[data-ghtab],[data-ghf],[data-ghfold],[data-ghdo],[data-ghopen],[data-ghurl],[data-ghcheck1],[data-ghseg],[data-ghrefresh],#gh-all,#gh-stop,#gh-check,#gh-in,#gh-in-user,#gh-out,#gh-pick,#gh-dirreset,#gh-on,#gh-off");
  if (!t) return;
  const d = t.dataset;
  if (d.ghtab) { go(d.ghtab); return; }
  if (d.ghf) { U.filter = d.ghf; render(); return; }
  if (d.ghfold) { U.open = U.open === d.ghfold ? null : d.ghfold; render(); return; }
  if (d.ghdo) { act(() => inv("gh_backup", {repos: [d.ghdo]})); return; }
  if (d.ghopen) { inv("open_path", {path: d.ghopen}).catch(x => say(errMsg(x))); return; }
  if (d.ghurl) { inv("open_url", {url: d.ghurl}).catch(() => { try { T.opener.openUrl(d.ghurl); } catch (x) { say(d.ghurl); } }); return; }
  if (d.ghcheck1) { check([d.ghcheck1]); return; }
  if (d.ghseg) { set({[d.ghseg]: d.v}); return; }
  if (t.hasAttribute("data-ghrefresh")) { refresh(); return; }
  switch (t.id) {
    case "gh-all": act(() => inv("gh_backup", {repos: null})); return;
    case "gh-stop": act(() => inv("gh_stop"), "Stopping after this step. Half-downloaded files go on from where they stopped next time."); return;
    case "gh-check": check(null); return;
    case "gh-in": { const v = ($("#gh-token") || {}).value || ""; if (!v.trim()) { say("Paste the token first."); return; } connect(v, ""); return; }
    case "gh-in-user": { const v = ($("#gh-user") || {}).value || ""; if (!v.trim()) { say("Type your GitHub user name first."); return; } connect("", v); return; }
    case "gh-out": act(() => inv("gh_disconnect"), "Disconnected from GitHub. Your backups stay on the drive."); return;
    case "gh-pick": { let p = null; try { p = await T.dialog.open({directory: true, title: "The folder for your GitHub backups"}); } catch (x) {} if (p) await set({dir: p}); return; }
    case "gh-dirreset": set({dir: ""}); return;
    case "gh-on": set({on: true}); return;
    case "gh-off": set({on: false}); return;
  }
});
document.addEventListener("change", e => { const k = e.target.dataset && e.target.dataset.ghck; if (k) set({[k]: e.target.checked}); });
document.addEventListener("input", e => { if (e.target.id === "gh-q") { U.q = e.target.value; render(); } });
document.addEventListener("keydown", e => { if (e.key === "Enter" && e.target.id === "gh-token") $("#gh-in").click(); if (e.key === "Enter" && e.target.id === "gh-user") $("#gh-in-user").click(); });
async function check(list) {
  U.check = {at: 0, of: 0, repo: "", file: ""}; render();
  try { const n = await inv("gh_check", {repos: list}); say(n ? `${plural(n, "file", "files")} checked against GitHub's checksums` : "No release files to check"); } catch (e) { say(errMsg(e)); }
  U.check = null; await load();
}

const L = T.event.listen;
L("gh-progress", e => { if (!V) return; const was = V.job.running; V.job = e.payload; if (was && !e.payload.running) load(); else renderSoon(); });
L("gh-changed", () => load());
L("gh-refresh", e => { U.refresh = e.payload; renderSoon(); });
L("gh-check", e => { U.check = e.payload.end ? null : e.payload; renderSoon(); });

// ---------- hooks into the rest of the app (after preview.js) ----------
window.addEventListener("DOMContentLoaded", () => {
  if (typeof window.homeItems === "function") {
    const orig = window.homeItems;
    window.homeItems = function () { const it = orig.apply(this, arguments); try { const g = homeItem(); if (g) it.push(g); } catch (e) {} return it; };
    try { if (typeof GO === "object") GO.ghrepo = () => go("ghrepo"); } catch (e) {}
  }
  // the More menu on the phone
  document.addEventListener("click", e => {
    if (!e.target.closest(".tab-more")) return;
    setTimeout(() => {
      const menu = $(".more-menu"); if (!menu || menu.hidden || menu.querySelector("[data-ghtab]")) return;
      menu.insertAdjacentHTML("beforeend", (V && V.on && V.signed ? [["ghrepo", "GitHub"]] : []).concat([["ghset", "GitHub Settings"]])
        .map(([k, l]) => `<button role="menuitem" data-ghtab="${k}"><span>${l}</span><span class="muted">${esc($("#n-" + k).textContent)}</span></button>`).join(""));
      menu.querySelectorAll("[data-ghtab]").forEach(x => x.addEventListener("click", () => menu.hidden = true));
    }, 0);
  }, true);
  document.querySelectorAll(".gh-tab").forEach(t => t.addEventListener("click", () => load()));
  load().then(selftest);
  // while a backup runs, keep the numbers fresh
  setInterval(() => { if (V && V.job.running && (visible("ghrepo") || visible("home"))) load(); }, 4000);
});

// ---------- self-test of this module (only with EMUVAULT_GH_SELFTEST) ----------
async function selftest() {
  const out = await inv("gh_selftest_path").catch(() => ""); if (!out) return;
  const r = [], w = ms => new Promise(res => setTimeout(res, ms)), I = inv;
  const step = async (n, f) => { try { r.push(n + ": " + JSON.stringify(await f())); } catch (e) { r.push(n + ": ERR " + errMsg(e)); } };
  const sum = v => v.repos.map(x => [x.full, x.st, x.code, x.wiki, x.files.map(f => f.name + "=" + f.st).join(","), x.err]);
  const user = await I("gh_selftest_user");
  await step("view off", async () => { const v = await I("gh_view"); return [v.on, v.signed]; });
  await step("bad user", () => I("gh_connect", {token: "", user: "this-user-does-not-exist-emuvault-xyz"}));
  await step("settings", () => I("gh_set", {s: {rel: "all", wiki: true, auto: false, dir: out.replace(/\/[^/]+$/, "") + "/ghdir"}}));
  const tk = user.startsWith("token:") ? user.slice(6) : "";
  await step("wrong token", () => I("gh_connect", {token: "wrong", user: ""}));
  await step("connect", () => I("gh_connect", tk ? {token: tk, user: ""} : {token: "", user}));
  for (let i = 0; i < 120 && (await I("gh_view")).refreshing; i++) await w(500);
  await w(500);
  let v = await I("gh_view"); r.push("after list: " + JSON.stringify(sum(v)) + " sum " + JSON.stringify(v.sum));
  go("ghrepo"); await w(600); r.push("page: " + ($("#view-ghrepo .gog-found b, #view-ghrepo .gog-paused b") || {}).textContent + " rows " + document.querySelectorAll("#view-ghrepo .gog-row").length + " title " + $("#ptitle").textContent);
  await step("backup all", () => I("gh_backup", {repos: null}));
  await w(1500); await step("while running", async () => { const j = (await I("gh_view")).job; return [j.running, j.n, j.of, j.step]; });
  for (let i = 0; i < 600 && (await I("gh_view")).job.running; i++) await w(1000);
  v = await I("gh_view"); r.push("after backup: " + JSON.stringify(sum(v)) + " job " + JSON.stringify(v.job) + " sum " + JSON.stringify(v.sum));
  await step("again", async () => { await I("gh_backup", {repos: null}); for (let i = 0; i < 300 && (await I("gh_view")).job.running; i++) await w(500); const x = await I("gh_view"); return [x.job.errors, sum(x)]; });
  await step("third time (nothing new to fetch)", async () => { await I("gh_backup", {repos: ["DRetro83/emu-vault"]}); for (let i = 0; i < 300 && (await I("gh_view")).job.running; i++) await w(500); const x = await I("gh_view"); return [x.job.errors, sum(x)]; });
  await step("keep only latest release", () => I("gh_set", {s: {rel: "1"}}));
  v = await I("gh_view"); r.push("latest only: " + JSON.stringify(sum(v)) + " older " + v.repos.map(x => x.older));
  go("ghrepo"); await w(600); U.open = "DRetro83/emu-vault"; render(); await w(300); r.push("open row: " + [...document.querySelectorAll("#view-ghrepo .gog-det tr")].map(tr => tr.textContent.replace(/\s+/g, " ").trim()).join(" | "));
  await step("check", () => I("gh_check", {repos: null}));
  v = await I("gh_view"); r.push("after check: " + JSON.stringify(sum(v)));
  go("home"); await w(600); r.push("home: " + ([...document.querySelectorAll("#view-home .hrow b")].map(b => b.textContent).find(t => t.startsWith("GitHub")) || "no GitHub row"));
  go("ghset"); await w(400); r.push("settings page: " + [...document.querySelectorAll("#view-ghset h2")].map(h => h.textContent).join(" | "));
  await step("disconnect", () => I("gh_disconnect"));
  await I("write_text", {path: out, text: r.join("\n") + "\n"});
}
window.EVGH = {load, get view() { return V; }};
} catch (err) { console.error("GitHub module failed, the rest of Emu Vault keeps working:", err); }
})();
