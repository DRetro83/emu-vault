// 0.16.6: GOG › Settings › Old versions: clean up the older installers already on the drive, for all games at once.
// Own module: remove this file and its line in index.html (tools/mkui.py), and gogold.rs, to take it out.
(() => {
const T = window.__TAURI__; if (!T) return;
const inv = (c, a) => T.core.invoke(c, a);
const say = m => { if (typeof window.toast === "function") window.toast(m); };
const GB = b => b >= 1e9 ? (b / 1e9).toFixed(1) + " GB" : Math.max(1, Math.round(b / 1e6)) + " MB";
let sum = null, busy = false, asking = false, sure = false;

function html(){
  if (busy) return `<button class="btn small" disabled>Cleaning up…</button>`;
  if (!sum) return `<p class="hint" style="margin:0">Looking for older files…</p>`;
  if (!sum.files) return `<p class="hint" style="margin:0">No older files on the drive.</p>`;
  const what = sum.mode === "delete" ? "Delete them" : "Move them to _duplicates";
  const txt = `${sum.files} older file${sum.files === 1 ? "" : "s"} in ${sum.games} game${sum.games === 1 ? "" : "s"} · ${GB(sum.bytes)}`;
  if (sure) return `<p class="hint" style="margin:0">${txt}. ${sum.mode === "delete" ? "They are deleted, not moved to the trash." : ""} Sure?</p><div style="display:flex;gap:8px;margin-top:6px"><button class="btn small primary" data-gogoldgo="yes">${what}</button><button class="btn small" data-gogoldgo="no">No</button></div>`;
  return `<p class="hint" style="margin:0">${txt}. Only games whose newest version is complete; the newest stays.</p><div style="margin-top:6px"><button class="btn small" data-gogoldgo="ask">${what}</button></div>`;
}
function paint(){
  const seg = document.querySelector("[data-gogold]"); if (!seg) return;
  const field = seg.closest(".field"); if (!field) return;
  let box = document.getElementById("gogold-clean");
  if (!box){
    box = document.createElement("div"); box.id = "gogold-clean"; box.className = "field";
    field.insertAdjacentElement("afterend", box);
    if (!sum) load();
  }
  const h = `<span class="lbl">Older files already on the drive</span>${html()}`;
  if (box.innerHTML !== h) box.innerHTML = h;
}
async function load(){
  if (asking) return; asking = true;
  try { sum = await inv("gog_old_sum"); } catch (e) { sum = { files: 0, games: 0, bytes: 0, mode: "delete" }; }
  asking = false; paint();
}
document.addEventListener("click", async e => {
  const b = e.target.closest && e.target.closest("[data-gogoldgo]"); if (!b) return;
  e.preventDefault();
  const w = b.dataset.gogoldgo;
  if (w === "ask"){ sure = true; paint(); return; }
  if (w === "no"){ sure = false; paint(); return; }
  sure = false; busy = true; paint();
  try {
    const r = await inv("gog_old_clean");
    say(`${r.files} older file${r.files === 1 ? "" : "s"} ${r.mode === "delete" ? "deleted" : "moved to _duplicates"} · ${GB(r.bytes)} free`);
  } catch (err) { say(String(err)); }
  busy = false; sum = null; load();
});
// GOG redraws its settings often: put the box back each time, and look again after an Update list
new MutationObserver(() => { if (!document.getElementById("gogold-clean") && document.querySelector("[data-gogold]")) paint(); }).observe(document.body, { childList: true, subtree: true });
try { T.event.listen("gog-view", () => { if (!busy){ sum = null; if (document.querySelector("[data-gogold]")) load(); } }); } catch (e) {}
document.addEventListener("click", e => { if (e.target.closest && e.target.closest("[data-gogold]")) setTimeout(() => { sum = null; load(); }, 300); });
})();
