use crate::outputs::Artifact;
use chrono::{Local, NaiveDateTime, TimeZone};
use serde::{Deserialize, Serialize};
use std::{
    collections::hash_map::DefaultHasher,
    fs,
    hash::{Hash, Hasher},
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

#[derive(Clone)]
pub struct Recording {
    pub path: PathBuf,
    pub start: i64,
    pub owner: String,
    pub game_hint: Option<u64>,
    bytes: u64,
    modified: u128,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Summary {
    pub champion: String,
    pub win: bool,
    pub kills: u64,
    pub deaths: u64,
    pub assists: u64,
    pub duration: u64,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Game {
    pub id: u64,
    pub creation: i64,
    pub owner: String,
    pub participant: u64,
    pub summary: Summary,
    pub events_ms: Option<Vec<u64>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub outputs: Vec<Artifact>,
}

pub const MATCH_WINDOW_MS: u64 = 180_000;
fn start_time(name: &str) -> Option<i64> {
    let lower = name.to_ascii_lowercase();
    let stamp = lower.strip_prefix("record")?.strip_suffix(".mp4")?;
    if stamp.len() != 15
        || stamp.as_bytes()[8] != b'-'
        || !stamp
            .bytes()
            .enumerate()
            .all(|(i, c)| i == 8 || c.is_ascii_digit())
    {
        return None;
    }
    let time = NaiveDateTime::parse_from_str(stamp, "%Y%m%d-%H%M%S").ok()?;
    Some(
        Local
            .from_local_datetime(&time)
            .single()?
            .timestamp_millis(),
    )
}
fn named(p: &Path, s: &str) -> bool {
    p.file_name()
        .and_then(|v| v.to_str())
        .is_some_and(|n| n.eq_ignore_ascii_case(s))
}
fn modified_ns(m: &fs::Metadata) -> Option<u128> {
    Some(
        m.modified()
            .ok()?
            .duration_since(UNIX_EPOCH)
            .ok()?
            .as_nanos(),
    )
}
fn markers(account: &Path) -> Vec<(u64, u128)> {
    let Ok(entries) = fs::read_dir(account) else {
        return vec![];
    };
    entries
        .flatten()
        .filter_map(|e| {
            let id = e.file_name().to_str()?.parse::<u64>().ok()?;
            if !e.file_type().ok()?.is_dir() {
                return None;
            }
            let m = fs::metadata(e.path().join(format!("e_d_{id}"))).ok()?;
            Some((id, modified_ns(&m)?))
        })
        .collect()
}
fn marker_hint(markers: &[(u64, u128)], end: u128) -> Option<u64> {
    let mut near = markers
        .iter()
        .filter(|(_, t)| t.abs_diff(end) <= 120_000_000_000);
    let &(id, _) = near.next()?;
    near.next().is_none().then_some(id)
}

/// Read only <logged-in PUUID>/record INSIDE the explicitly selected directory.
/// Do not go up to sibling accounts, enumerate their files, or attribute a loose
/// MP4 to a player on filename/time alone. PUUID comes from current-summoner.
pub fn scan(root: &Path, owner: &str) -> Result<Vec<Recording>, String> {
    if !root.is_dir() {
        return Err(format!("录像目录不存在或无法访问：{}", root.display()));
    }
    if owner.is_empty()
        || !owner
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err("无效的登录账号标识。".into());
    }
    let dir = if named(root, "record") && root.parent().is_some_and(|p| named(p, owner)) {
        root.to_owned()
    } else if named(root, owner) {
        root.join("record")
    } else if root.join("lolhighlight").is_dir() {
        root.join("lolhighlight").join(owner).join("record")
    } else {
        root.join(owner).join("record")
    };
    if !dir.is_dir() {
        return Ok(Vec::new());
    }
    let ids = markers(dir.parent().ok_or("无法识别录像账号目录。")?);
    let mut out = Vec::new();
    for e in fs::read_dir(&dir).map_err(|e| format!("无法读取录像目录：{e}"))? {
        let e = e.map_err(|e| e.to_string())?;
        let Some(start) = start_time(&e.file_name().to_string_lossy()) else {
            continue;
        };
        if !e.file_type().map_err(|e| e.to_string())?.is_file() {
            continue;
        }
        let m = e.metadata().map_err(|e| e.to_string())?;
        out.push(Recording {
            path: e.path(),
            start,
            owner: owner.to_ascii_lowercase(),
            bytes: m.len(),
            game_hint: modified_ns(&m).and_then(|t| marker_hint(&ids, t)),
            modified: modified_ns(&m).unwrap_or_default(),
        });
    }
    out.sort_by(|a, b| b.start.cmp(&a.start).then_with(|| a.path.cmp(&b.path)));
    Ok(out)
}

impl Recording {
    pub fn unchanged(&self) -> bool {
        fs::symlink_metadata(&self.path).is_ok_and(|m| {
            m.is_file()
                && self.bytes == m.len()
                && self.modified == modified_ns(&m).unwrap_or_default()
        })
    }
    pub fn match_game<'a>(&self, games: &'a [Game]) -> Option<&'a Game> {
        let mut possible = games.iter().filter(|g| {
            self.game_hint.is_none_or(|id| id == g.id)
                && self.owner.eq_ignore_ascii_case(&g.owner)
                && self.start.abs_diff(g.creation) <= MATCH_WINDOW_MS
        });
        let g = possible.next()?;
        possible.next().is_none().then_some(g)
    }
    pub fn cache_path(&self, cache: &Path) -> PathBuf {
        let mut key = DefaultHasher::new();
        (&self.path, self.bytes, self.modified).hash(&mut key);
        cache.join(format!("{:016x}.json", key.finish()))
    }
    pub fn cached(&self, cache: &Path) -> Option<Game> {
        let g: Game = serde_json::from_slice(&fs::read(self.cache_path(cache)).ok()?).ok()?;
        self.match_game(std::slice::from_ref(&g))?;
        Some(g)
    }
}
pub fn save_json(path: &Path, value: &impl Serialize) -> Result<(), String> {
    let dir = path.parent().ok_or("无效保存路径")?;
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let mut f = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
    serde_json::to_writer(&mut f, value).map_err(|e| e.to_string())?;
    f.persist(path)
        .map_err(|e| format!("无法保存 {}：{e}", path.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scope_and_cached_owner_are_enforced() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("lolhighlight");
        let own = root.join("owner-a").join("record");
        let other = root.join("owner-b").join("record");
        let name = "record20261123-210809.mp4";
        for d in [&own, &other] {
            fs::create_dir_all(d.join("集锦")).unwrap();
            fs::write(d.join(name), b"original").unwrap();
            fs::write(d.join("集锦").join(name), b"not a game").unwrap();
        }
        fs::write(root.join(name), b"unknown owner").unwrap();
        for d in [t.path(), &root, &own, own.parent().unwrap()] {
            let list = scan(d, "owner-a").unwrap();
            assert_eq!(list.len(), 1);
            assert_eq!(list[0].path, own.join(name));
        }
        assert!(scan(&other, "owner-a").unwrap().is_empty());
        assert_eq!(scan(&root, "owner-b").unwrap()[0].path, other.join(name));
        assert!(scan(&root, "../owner-b").is_err());
        let r = scan(&own, "owner-a").unwrap().remove(0);
        let mut g:Game=serde_json::from_value(serde_json::json!({"id":1,"creation":r.start,"owner":"owner-b","participant":8,"summary":{"champion":"安妮","kills":1,"deaths":1,"assists":2,"win":true,"duration":600},"events_ms":[1000]})).unwrap();
        save_json(&r.cache_path(t.path()), &g).unwrap();
        assert!(r.cached(t.path()).is_none());
        g.owner = "OWNER-A".into();
        save_json(&r.cache_path(t.path()), &g).unwrap();
        assert_eq!(r.cached(t.path()).unwrap().id, 1);
        assert!(r.match_game(&[g.clone(), g]).is_none());
        fs::write(&r.path, b"changed").unwrap();
        assert!(!r.unchanged());
        assert!(scan(&own, "owner-a").unwrap()[0].cached(t.path()).is_none());
    }
}
