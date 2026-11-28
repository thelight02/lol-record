use serde::Serialize;
use serde_json::Value;

/// Only returned after current-summoner succeeds on a running client. A PUUID
/// in an old recording directory or cache is never evidence of a live session.
#[derive(Clone, Serialize)]
pub struct Account {
    pub puuid: String,
    pub label: String,
    pub level: Option<u64>,
}

fn text<'a>(v: &'a Value, field: &str) -> Option<&'a str> {
    v[field].as_str().map(str::trim).filter(|s| !s.is_empty())
}

impl Account {
    pub fn from_summoner(me: &Value) -> Result<Self, String> {
        let puuid = text(me, "puuid")
            .filter(|id| {
                id.len() <= 128
                    && id
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
                    && *id != "00000000-0000-0000-0000-000000000000"
            })
            .ok_or("请先登录英雄联盟客户端。")?
            .to_ascii_lowercase();
        let name = text(me, "gameName")
            .or_else(|| text(me, "displayName"))
            .or_else(|| text(me, "summonerName"));
        let label = match (name, text(me, "tagLine").map(|s| s.trim_start_matches('#'))) {
            (Some(n), Some(t)) if !t.is_empty() && !n.contains('#') => format!("{n}#{t}"),
            (Some(n), _) => n.into(),
            _ => format!("ID {}…", puuid.chars().take(8).collect::<String>()),
        };
        Ok(Self {
            puuid,
            label,
            level: me["summonerLevel"].as_u64().filter(|n| *n > 0),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn identity_is_not_the_nickname() {
        let a = Account::from_summoner(
            &json!({"puuid":"a-A","gameName":"小明","tagLine":"#42","summonerLevel":3}),
        )
        .unwrap();
        assert_eq!(
            (a.puuid.as_str(), a.label.as_str(), a.level),
            ("a-a", "小明#42", Some(3))
        );
        for id in ["", "..", "id/path", "00000000-0000-0000-0000-000000000000"] {
            assert!(Account::from_summoner(&json!({"puuid":id})).is_err());
        }
    }
}
