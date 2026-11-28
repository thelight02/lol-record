//! Read-only client. Credentials never leave Rust or the loopback interface.
use crate::{
    account::Account,
    library::{Game, Recording, Summary, MATCH_WINDOW_MS},
};
use reqwest::{blocking::Client, redirect::Policy};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    fs,
    time::Duration,
};
use sysinfo::{ProcessRefreshKind, System, UpdateKind};

fn credentials() -> Result<Vec<(u16, String)>, String> {
    let mut sys = System::new();
    sys.refresh_processes_specifics(
        ProcessRefreshKind::new()
            .with_cmd(UpdateKind::Always)
            .with_exe(UpdateKind::Always),
    );
    let mut found = false;
    let mut endpoints = Vec::new();
    for process in sys.processes().values().filter(|p| {
        p.name()
            .trim_end_matches(".exe")
            .eq_ignore_ascii_case("LeagueClientUx")
    }) {
        found = true;
        let arg = |key: &str| {
            process.cmd().iter().find_map(|s| {
                s.trim_matches('"')
                    .strip_prefix(key)
                    .map(|v| v.trim_matches('"'))
            })
        };
        if let (Some(port), Some(token)) = (
            arg("--app-port=").and_then(|v| v.parse().ok()),
            arg("--remoting-auth-token="),
        ) {
            if !token.is_empty() {
                endpoints.push((port, token.to_owned()));
                continue;
            }
        }
        if let Some(file) = process
            .exe()
            .and_then(|p| p.parent())
            .and_then(|p| fs::read_to_string(p.join("lockfile")).ok())
        {
            let parts: Vec<_> = file.trim().split(':').collect();
            if let [_, _, port, token, "https"] = parts.as_slice() {
                if let Ok(port) = port.parse() {
                    if !token.is_empty() {
                        endpoints.push((port, token.to_string()));
                    }
                }
            }
        }
    }
    endpoints.sort_unstable_by_key(|(port, _)| *port);
    endpoints.dedup_by_key(|(port, _)| *port);
    if !endpoints.is_empty() {
        return Ok(endpoints);
    }
    Err(if found {
        "无法读取客户端连接信息。请以与客户端相同的权限运行本程序，然后刷新。"
    } else {
        "请打开英雄联盟客户端并登录录制此局的账号，然后刷新。"
    }
    .into())
}

struct LocalApi {
    client: Client,
    port: u16,
    token: String,
}
impl LocalApi {
    fn get(&self, endpoint: &str) -> Result<Value, String> {
        self.client
            .get(format!("https://127.0.0.1:{}{}", self.port, endpoint))
            .basic_auth("riot", Some(&self.token))
            .send()
            .and_then(|r| r.error_for_status())
            .and_then(|r| r.json())
            .map_err(|e| {
                format!(
                    "客户端未能返回对局数据（{}），请登录对应账号后重试。",
                    e.status()
                        .map(|s| s.as_u16().to_string())
                        .unwrap_or_else(|| "连接失败".into())
                )
            })
    }
}
pub struct Lcu {
    api: LocalApi,
    pub account: Account,
}
impl Lcu {
    /// The switcher is populated exclusively from live and authenticated clients.
    pub fn sessions() -> Result<Vec<Self>, String> {
        let endpoints = credentials()?;
        let client = Client::builder()
            .no_proxy()
            .redirect(Policy::none())
            .danger_accept_invalid_certs(true)
            .timeout(Duration::from_secs(10))
            .build()
            .map_err(|e| e.to_string())?;
        let mut live = Vec::new();
        for (port, token) in endpoints {
            let api = LocalApi {
                client: client.clone(),
                port,
                token,
            };
            if let Ok(account) = api
                .get("/lol-summoner/v1/current-summoner")
                .and_then(|me| Account::from_summoner(&me))
            {
                live.push(Self { api, account });
            }
        }
        live.sort_by(|a, b| a.account.puuid.cmp(&b.account.puuid));
        live.dedup_by(|a, b| a.account.puuid == b.account.puuid);
        if live.is_empty() {
            return Err("没有可验证的登录账号，请登录客户端后刷新。".into());
        }
        Ok(live)
    }
    pub fn require(owner: &str) -> Result<Self, String> {
        Self::sessions()?
            .into_iter()
            .find(|s| s.account.puuid.eq_ignore_ascii_case(owner))
            .ok_or_else(|| "账号已退出或切换，请刷新对局列表。".into())
    }
    pub fn verify(&self) -> Result<(), String> {
        let now = Account::from_summoner(&self.api.get("/lol-summoner/v1/current-summoner")?)?;
        if now.puuid != self.account.puuid {
            return Err("登录账号已变化，请刷新。".into());
        }
        Ok(())
    }
    pub fn champions(&self) -> HashMap<i64, String> {
        self.api
            .get("/lol-game-data/assets/v1/champion-summary.json")
            .ok()
            .and_then(|j| j.as_array().cloned())
            .unwrap_or_default()
            .iter()
            .filter_map(|v| Some((v["id"].as_i64()?, v["name"].as_str()?.to_owned())))
            .collect()
    }
    pub fn games_for(&self, pending: &[&Recording], champions: &HashMap<i64, String>) -> Vec<Game> {
        let Some(oldest) = pending.iter().map(|r| r.start).min() else {
            return Vec::new();
        };
        let owner = &self.account.puuid;
        let mut result = Vec::new();
        let mut seen = HashSet::new();
        let mut begin = 0;
        while begin < 2000 {
            let url = format!(
                "/lol-match-history/v1/products/lol/current-summoner/matches?begIndex={begin}&endIndex={}",
                begin + 19
            );
            // Some regions return an error instead of an empty last page. Keep the
            // verified games from earlier pages rather than hiding the entire library.
            let Ok(page) = self.api.get(&url) else { break };
            let Some(games) = page["games"]["games"].as_array() else {
                break;
            };
            let prev = seen.len();
            for v in games {
                if let Some(id) = v["gameId"].as_u64() {
                    if seen.insert(id) {
                        if let Some(g) = owned_game(v, owner, champions) {
                            result.push(g);
                        }
                    }
                }
            }
            if prev == seen.len()
                || games
                    .iter()
                    .filter_map(|v| v["gameCreation"].as_i64())
                    .min()
                    .is_some_and(|t| t < oldest - MATCH_WINDOW_MS as i64)
            {
                break;
            }
            begin += games.len();
        }
        // CN clients can repeat the first 20 games regardless of page index.
        // Probe only actual candidate IDs found in THIS recording owner's directory.
        let missing: HashSet<_> = pending
            .iter()
            .filter(|r| r.owner.eq_ignore_ascii_case(owner) && r.match_game(&result).is_none())
            .filter_map(|r| r.game_hint)
            .collect();
        let ids: Vec<_> = missing.into_iter().collect();
        std::thread::scope(|scope| {
            let mut workers = Vec::new();
            for batch in ids.chunks(ids.len().div_ceil(4).max(1)) {
                workers.push(scope.spawn(move || {
                    batch
                        .iter()
                        .filter_map(|&id| {
                            let v = self
                                .api
                                .get(&format!("/lol-match-history/v1/games/{id}"))
                                .ok()?;
                            let g = owned_game(&v, owner, champions)?;
                            (g.id == id).then_some(g)
                        })
                        .collect::<Vec<_>>()
                }));
            }
            for w in workers {
                if let Ok(batch) = w.join() {
                    for g in batch {
                        if !result.iter().any(|e| e.id == g.id) {
                            result.push(g);
                        }
                    }
                }
            }
        });
        result
    }
    pub fn events(&self, g: &Game) -> Result<Vec<u64>, String> {
        if !self.account.puuid.eq_ignore_ascii_case(&g.owner) {
            return Err("此对局不属于当前登录账号。".into());
        }
        // Check server and participant as well as the directory owner.
        let detail = self
            .api
            .get(&format!("/lol-match-history/v1/games/{}", g.id))?;
        let checked = owned_game(&detail, &g.owner, &HashMap::new())
            .filter(|v| v.id == g.id && v.creation == g.creation && v.participant == g.participant);
        if checked.is_none() {
            return Err("当前客户端无法核实该录像的对局账号，请登录录像所属账号再试。".into());
        }
        times(
            &self
                .api
                .get(&format!("/lol-match-history/v1/game-timelines/{}", g.id))
                .map_err(|e| format!("未获取到该局时间线：{e}"))?,
            g,
        )
    }
}

fn owned_game(v: &Value, owner: &str, champions: &HashMap<i64, String>) -> Option<Game> {
    let identity = v["participantIdentities"].as_array()?.iter().find(|p| {
        p["player"]["puuid"]
            .as_str()
            .is_some_and(|s| s.eq_ignore_ascii_case(owner))
    })?;
    let id = identity["participantId"].as_u64()?;
    let p = v["participants"]
        .as_array()?
        .iter()
        .find(|p| p["participantId"].as_u64() == Some(id))?;
    let s = &p["stats"];
    let cid = p["championId"].as_i64()?;
    let champion = champions
        .get(&cid)
        .cloned()
        .or_else(|| p["championName"].as_str().map(str::to_owned))
        .unwrap_or_else(|| format!("英雄 #{cid}"));
    Some(Game {
        id: v["gameId"].as_u64()?,
        creation: v["gameCreation"].as_i64()?,
        owner: owner.to_ascii_lowercase(),
        outputs: Vec::new(),
        participant: id,
        events_ms: None,
        summary: Summary {
            champion,
            win: s["win"].as_bool()?,
            kills: s["kills"].as_u64()?,
            deaths: s["deaths"].as_u64()?,
            assists: s["assists"].as_u64()?,
            duration: v["gameDuration"].as_u64()?,
        },
    })
}

fn times(timeline: &Value, g: &Game) -> Result<Vec<u64>, String> {
    let mut out = Vec::new();
    let mut kills = 0;
    for f in timeline["frames"]
        .as_array()
        .ok_or("客户端没有这场对局的时间线。")?
    {
        for e in f["events"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|e| e["type"] == "CHAMPION_KILL")
        {
            if e["killerId"].as_u64() == Some(g.participant) {
                kills += 1;
            } else if !e["assistingParticipantIds"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|p| p.as_u64() == Some(g.participant))
            {
                continue;
            }
            out.push(e["timestamp"].as_u64().ok_or("击杀事件缺少时间。")?);
        }
    }
    if kills != g.summary.kills || out.len() as u64 != kills + g.summary.assists {
        return Err("对局时间线与战绩不一致，未生成视频。请稍后重试。".into());
    }
    out.sort_unstable();
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn only_own_champion_kills_and_assists() {
        let v = json!({"gameId":42,"gameCreation":100000,"gameDuration":1234,"participantIdentities":[{"participantId":8,"player":{"puuid":"me"}}],"participants":[{"participantId":1},{"participantId":8,"championId":1,"stats":{"kills":1,"deaths":2,"assists":1,"win":true}}]});
        assert!(owned_game(&v, "other", &HashMap::new()).is_none());
        let g = owned_game(&v, "ME", &HashMap::from([(1, "安妮".into())])).unwrap();
        assert_eq!(g.summary.champion, "安妮");
        let tl = json!({"frames":[{"events":[{"type":"CHAMPION_KILL","timestamp":20000,"killerId":8},{"type":"CHAMPION_KILL","timestamp":10000,"killerId":1,"assistingParticipantIds":[8]},{"type":"ELITE_MONSTER_KILL","killerId":8},{"type":"CHAMPION_KILL","victimId":8,"killerId":2}]}]});
        assert_eq!(times(&tl, &g).unwrap(), [10000, 20000]);
        assert!(times(&json!({"frames":[]}), &g).is_err());
    }
}
