//! 0.16.6: clean up the older GOG installers that are already on the drive, for all games at once.
//! (Until 0.16.5 older Linux .sh installers weren't recognised, so they stayed after every update.)
//! Only games whose newest files are all there and correct are cleaned; the GOG setting "Old versions"
//! decides: deleted, or moved to _duplicates.
//! Take it out: remove this file, `mod gogold;` and its two commands in lib.rs, and ui/gogold.js.

use crate::gog::{cfg, finish_game, fresh_view, gog_dir, view_blocking, GView};
use crate::Core;
use serde::Serialize;
use tauri::Emitter;

#[derive(Serialize, Default)]
pub struct OldSum {
    pub games: usize,
    pub files: usize,
    pub bytes: u64,
    /// "delete" | "dup"
    pub mode: String,
}

/// A game whose newest installers are all in: its older files can go.
fn ready(g: &GView) -> bool {
    !g.old.is_empty() && (g.st == "ok" || g.st == "extra")
}

fn sum(core: &Core) -> Result<(OldSum, Vec<GView>), String> {
    let v = view_blocking(core)?;
    let dir = gog_dir(core);
    let mut s = OldSum { mode: cfg().old.clone(), ..Default::default() };
    let games: Vec<GView> = v.games.into_iter().filter(ready).collect();
    for g in &games {
        s.games += 1;
        for rel in &g.old {
            s.files += 1;
            s.bytes += std::fs::metadata(dir.join(rel)).map(|m| m.len()).unwrap_or(0);
        }
    }
    Ok((s, games))
}

/// How many older files there are, and how much room they take.
#[tauri::command]
pub async fn gog_old_sum(core: tauri::State<'_, Core>) -> Result<OldSum, String> {
    sum(&core).map(|x| x.0)
}

/// Remove (or move to _duplicates) the older files of every game that's complete.
#[tauri::command]
pub async fn gog_old_clean(app: tauri::AppHandle, core: tauri::State<'_, Core>) -> Result<OldSum, String> {
    let core: &Core = &core;
    let (s, games) = sum(core)?;
    let dir = gog_dir(core);
    for g in &games {
        finish_game(core, &dir, g, &s.mode);
    }
    core.log(format!(
        "GOG: older files of {} game(s) {}: {} file(s), {:.1} GB",
        s.games,
        if s.mode == "delete" { "deleted" } else { "moved to _duplicates" },
        s.files,
        s.bytes as f64 / 1e9
    ));
    if let Ok(v) = fresh_view(&app, core) {
        let _ = app.emit("gog-view", v);
    }
    Ok(s)
}

#[cfg(test)]
mod tests {
    use crate::gog::name_prefix;
    #[test]
    fn old_linux_and_windows_names() {
        // Linux .sh: the version is written with "_"
        assert_eq!(name_prefix("ai_war_2_6_000a_95427.sh", "6.000a").as_deref(), Some("ai_war_2_"));
        assert_eq!(name_prefix("ai_war_2_zenith_onslaught_6_000a_95427.sh", "6.000a").as_deref(), Some("ai_war_2_zenith_onslaught_"));
        // Windows: as it is
        assert_eq!(name_prefix("setup_ai_war_2_6.000a_(64bit)_(95426).exe", "6.000a").as_deref(), Some("setup_ai_war_2_"));
        // a version with a note after it
        assert_eq!(name_prefix("game_1_2_3_gog_45678.sh", "1.2.3 (gog-4)").as_deref(), Some("game_"));
        assert_eq!(name_prefix("game.sh", ""), None);
    }
}
