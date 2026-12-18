use anyhow::{ensure, Result};
use serde::Deserialize;
use std::io::BufRead;

pub const VERSION: u32 = 1;
pub const LIMIT: usize = 32768;

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Core {
    pub pid: u32,
    pub stamp: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Item {
    pub id: String,
    pub label: String,
    pub args: Vec<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Tray {
    #[serde(default)]
    pub hidden: bool,
    pub tooltip: String,
    pub menu: Vec<Item>,
    pub double_click: String,
    #[serde(default)]
    pub on_core_exit: Option<String>,
    #[serde(default)]
    pub icon: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Hello {
    pub version: u32,
    #[serde(rename = "type")]
    pub kind: String,
    pub session_id: String,
    pub app_id: String,
    pub core: Core,
    pub tray: Tray,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Request {
    pub version: u32,
    pub session_id: String,
    #[serde(rename = "type")]
    pub action: Action,
}

#[derive(Debug, Deserialize, PartialEq, Eq, Clone, Copy)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    Commit,
    Status,
    Release,
}

fn id(s: &str) -> bool {
    (1..=64).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}
fn text(s: &str, max: usize) -> bool {
    !s.trim().is_empty() && s.encode_utf16().count() <= max && !s.chars().any(char::is_control)
}
fn hex(s: &str, len: usize) -> bool {
    s.len() == len && s.bytes().all(|b| b.is_ascii_hexdigit())
}
impl Hello {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.version == VERSION && self.kind == "hello",
            "expected protocol 1 hello"
        );
        ensure!(
            id(&self.app_id) && hex(&self.session_id, 32),
            "invalid appId or sessionId"
        );
        ensure!(
            self.core.pid != 0 && hex(&self.core.stamp, 16),
            "invalid core identity"
        );
        self.tray.validate()
    }
}

impl Tray {
    fn validate(&self) -> Result<()> {
        let t = self;
        ensure!(
            text(&t.tooltip, 127) && (1..=32).contains(&t.menu.len()),
            "invalid tooltip or menu size"
        );
        if let Some(icon) = &t.icon {
            ensure!(
                id(icon) && icon.to_ascii_lowercase().ends_with(".ico"),
                "expected a local .ico filename"
            );
        }
        for (index, m) in t.menu.iter().enumerate() {
            ensure!(
                id(&m.id) && text(&m.label, 128) && !t.menu[..index].iter().any(|i| i.id == m.id),
                "invalid or duplicate menu item"
            );
            ensure!(
                m.args.len() <= 16 && m.args.iter().all(|v| text(v, 512)),
                "invalid arguments"
            );
        }
        for key in std::iter::once(&t.double_click).chain(t.on_core_exit.iter()) {
            ensure!(t.menu.iter().any(|i| &i.id == key), "unknown menu action");
        }
        Ok(())
    }
}
impl Request {
    pub fn check(&self, session: &str) -> Result<()> {
        ensure!(
            self.version == VERSION && self.session_id == session,
            "wrong session or version"
        );
        Ok(())
    }
}

pub fn line(reader: impl BufRead) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    reader.take(LIMIT as u64 + 1).read_until(b'\n', &mut data)?;
    ensure!(
        data.len() <= LIMIT && data.last() == Some(&b'\n'),
        "invalid or incomplete frame"
    );
    Ok(data)
}

// Control uses a fresh server challenge and client nonce per connection. Never
// transmit the session key over the reconnectable pipe.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ControlRequest {
    version: u32,
    #[serde(rename = "type")]
    pub action: Action,
    nonce: String,
    proof: String,
}

pub fn encode(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        write!(s, "{b:02x}").unwrap();
    }
    s
}

use hmac::{Hmac, Mac};
use sha2::Sha256;
fn mac(key: &str, message: &str) -> Hmac<Sha256> {
    let mut m =
        Hmac::<Sha256>::new_from_slice(key.as_bytes()).expect("HMAC accepts any key length");
    m.update(message.as_bytes());
    m
}
impl ControlRequest {
    pub fn verify(&self, key: &str, challenge: &str) -> Result<()> {
        let cmd = match self.action {
            Action::Status => "status",
            Action::Release => "release",
            _ => anyhow::bail!("not a control action"),
        };
        ensure!(
            self.version == VERSION && hex(&self.nonce, 32) && hex(&self.proof, 64),
            "invalid request"
        );
        let mut tag = [0u8; 32];
        for (i, b) in tag.iter_mut().enumerate() {
            *b = u8::from_str_radix(&self.proof[i * 2..i * 2 + 2], 16)?;
        }
        mac(key, &format!("v1:req:{challenge}:{}:{cmd}", self.nonce))
            .verify_slice(&tag)
            .map_err(|_| anyhow::anyhow!("invalid proof"))
    }
    pub fn response(&self, key: &str, challenge: &str, data: &str) -> Vec<u8> {
        let proof = encode(
            &mac(key, &format!("v1:res:{challenge}:{}:{data}", self.nonce))
                .finalize()
                .into_bytes(),
        );
        format!("{}\n", serde_json::json!({"data":data,"proof":proof})).into_bytes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};
    #[test]
    fn authenticated_control_is_bound_to_action_and_connection() {
        let nonce = "a".repeat(32);
        let tag = mac("key", &format!("v1:req:challenge:{nonce}:status"));
        let mut req = ControlRequest {
            version: 1,
            action: Action::Status,
            nonce,
            proof: encode(&tag.finalize().into_bytes()),
        };
        req.verify("key", "challenge").unwrap();
        assert!(!req.response("key", "challenge", "active").is_empty());
        assert!(req.verify("key", "changed").is_err());
        req.action = Action::Release;
        assert!(req.verify("key", "challenge").is_err());
    }
    #[test]
    fn tray_length_limits_are_in_utf16_units() {
        let mut v = config();
        v["tray"]["tooltip"] = json!("🦀".repeat(64));
        assert!(validate(v.clone()).is_err());
        v["tray"]["tooltip"] = json!("🦀".repeat(63));
        assert!(validate(v).is_ok());
    }

    fn config() -> Value {
        json!({"version":1,"type":"hello","sessionId":"0123456789abcdef0123456789abcdef","appId":"custom.gui",
            "core":{"pid":123,"stamp":"0000000000000001"},
            "tray":{"tooltip":"自定义","doubleClick":"open","menu":[{"id":"open","label":"启动","args":[]}]}})
    }
    fn validate(v: Value) -> Result<()> {
        serde_json::from_value::<Hello>(v)?.validate()
    }
    #[test]
    fn hidden_is_opt_in_and_requires_a_boolean() {
        let mut v = config();
        assert!(
            !serde_json::from_value::<Hello>(v.clone())
                .unwrap()
                .tray
                .hidden
        );
        v["tray"]["hidden"] = json!(true);
        let hello: Hello = serde_json::from_value(v.clone()).unwrap();
        hello.validate().unwrap();
        assert!(hello.tray.hidden);
        v["tray"]["hidden"] = json!("true");
        assert!(validate(v).is_err());
    }
    #[test]
    fn accepts_client_menu() {
        validate(config()).unwrap();
    }
    #[test]
    fn rejects_extra_program_duplicate_and_bad_action() {
        let mut v = config();
        v["tray"]["menu"][0]["program"] = json!("cmd.exe");
        assert!(validate(v).is_err());
        let mut v = config();
        let duplicate = v["tray"]["menu"][0].clone();
        v["tray"]["menu"].as_array_mut().unwrap().push(duplicate);
        assert!(validate(v).is_err());
        let mut v = config();
        v["tray"]["doubleClick"] = json!("missing");
        assert!(validate(v).is_err());
    }
    #[test]
    fn checks_wire_bounds_and_sessions() {
        assert!(line(&b"{}"[..]).is_err());
        assert!(line(&vec![0; LIMIT + 1][..]).is_err());
        let r: Request =
            serde_json::from_str(r#"{"version":1,"sessionId":"a","type":"commit"}"#).unwrap();
        assert_eq!(r.action, Action::Commit);
        assert!(r.check("b").is_err());
        let mut v = config();
        v["version"] = json!(2);
        assert!(validate(v).is_err());
    }
}
