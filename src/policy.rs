// Works out what an agent can actually do, from the policies 1Claw returns.
//
// Rules (same idea as the server):
//   - a policy applies when its path pattern matches and it lists the permission
//   - highest priority wins, and at equal priority deny beats allow
//   - no matching policy = no access
// The server is the source of truth, this is just so you can *see* it.

use crate::api::Policy;

/// `*` = anything inside one path segment, `**` = any number of segments,
/// `?` = one character.
pub fn glob_match(pattern: &str, path: &str) -> bool {
    let p: Vec<&str> = pattern.trim_matches('/').split('/').collect();
    let s: Vec<&str> = path.trim_matches('/').split('/').collect();
    match_segs(&p, &s)
}

fn match_segs(p: &[&str], s: &[&str]) -> bool {
    match p.first() {
        None => s.is_empty(),
        Some(&"**") => (0..=s.len()).any(|i| match_segs(&p[1..], &s[i..])),
        Some(seg) => !s.is_empty() && match_one(seg.as_bytes(), s[0].as_bytes()) && match_segs(&p[1..], &s[1..]),
    }
}

fn match_one(p: &[u8], s: &[u8]) -> bool {
    match p.first() {
        None => s.is_empty(),
        Some(b'*') => (0..=s.len()).any(|i| match_one(&p[1..], &s[i..])),
        Some(b'?') => !s.is_empty() && match_one(&p[1..], &s[1..]),
        Some(c) => s.first() == Some(c) && match_one(&p[1..], &s[1..]),
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Verdict {
    pub allowed: bool,
    /// id of the policy that decided it
    pub by: Option<String>,
    pub why: String,
}

fn expired(p: &Policy) -> bool {
    p.expires_at
        .as_deref()
        .and_then(|e| chrono::DateTime::parse_from_rfc3339(e).ok())
        .is_some_and(|e| e < chrono::Utc::now())
}

pub fn evaluate(policies: &[&Policy], path: &str, perm: &str) -> Verdict {
    let hits: Vec<&&Policy> = policies
        .iter()
        .filter(|p| !expired(p))
        .filter(|p| p.permissions.iter().any(|x| x == perm || x == "admin"))
        .filter(|p| glob_match(&p.secret_path_pattern, path))
        .collect();
    let Some(top) = hits.iter().map(|p| p.priority).max() else {
        return Verdict { allowed: false, by: None, why: "no rule matches".into() };
    };
    let best: Vec<&&&Policy> = hits.iter().filter(|p| p.priority == top).collect();
    let deny = best.iter().find(|p| p.effect.as_deref() == Some("deny"));
    match deny {
        Some(d) => Verdict { allowed: false, by: Some(d.id.clone()), why: format!("denied by {}", d.secret_path_pattern) },
        None => {
            let a = best[0];
            Verdict { allowed: true, by: Some(a.id.clone()), why: format!("allowed by {}", a.secret_path_pattern) }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pol(id: &str, pat: &str, perms: &[&str], effect: &str, prio: i64) -> Policy {
        serde_json::from_value(serde_json::json!({
            "id": id, "secret_path_pattern": pat, "principal_type": "agent", "principal_id": "a",
            "permissions": perms, "effect": effect, "priority": prio, "created_at": ""
        }))
        .unwrap()
    }

    #[test]
    fn globs() {
        assert!(glob_match("**", "a/b/c"));
        assert!(glob_match("db/**", "db/prod/url"));
        assert!(glob_match("db/**", "db"));
        assert!(glob_match("stripe/*", "stripe/secret_key"));
        assert!(!glob_match("stripe/*", "stripe/live/key"));
        assert!(glob_match("*/api-key", "openai/api-key"));
        assert!(glob_match("openai/key?", "openai/key2"));
        assert!(!glob_match("openai/*", "anthropic/key"));
    }

    #[test]
    fn deny_wins_at_same_priority() {
        let a = pol("1", "**", &["read"], "allow", 0);
        let d = pol("2", "stripe/**", &["read"], "deny", 0);
        let ps = vec![&a, &d];
        assert!(evaluate(&ps, "openai/key", "read").allowed);
        let v = evaluate(&ps, "stripe/secret_key", "read");
        assert!(!v.allowed);
        assert_eq!(v.by.as_deref(), Some("2"));
    }

    #[test]
    fn priority_beats_deny() {
        let a = pol("1", "stripe/webhook", &["read"], "allow", 10);
        let d = pol("2", "stripe/**", &["read"], "deny", 0);
        assert!(evaluate(&[&a, &d], "stripe/webhook", "read").allowed);
    }

    #[test]
    fn needs_the_permission() {
        let a = pol("1", "**", &["read"], "allow", 0);
        assert!(!evaluate(&[&a], "x", "write").allowed);
        assert!(!evaluate(&[], "x", "read").allowed);
    }
}
