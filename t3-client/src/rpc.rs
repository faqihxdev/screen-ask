use crate::{pairing, store};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{fs, time::Duration};
use url::Url;

pub struct Client {
    pub(super) origin: Url,
    pub(super) http: ureq::Agent,
    token: String,
    session: Option<String>,
    version: Option<String>,
    sequence: u64,
}

pub fn field<'a>(v: &'a Value, key: &str) -> Result<&'a str> {
    v[key]
        .as_str()
        .filter(|s| !s.is_empty())
        .with_context(|| format!("T3 response missing {key}."))
}

fn local(origin: &str) -> Result<Url> {
    let url = Url::parse(origin)?;
    ensure!(
        url.scheme() == "http"
            && matches!(url.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"))
            && url.path() == "/"
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none(),
        "Only a local T3 Code server is supported."
    );
    Ok(url)
}

fn upload_url(origin: &Url, path: &str) -> Result<Url> {
    let target = origin.join(path)?;
    ensure!(
        target.origin() == origin.origin()
            && target.username().is_empty()
            && target.password().is_none(),
        "Invalid upload destination."
    );
    Ok(target)
}

impl Client {
    pub fn paired() -> bool {
        store::read().is_some()
    }
    pub fn installed() -> bool {
        store::cli().is_file()
    }
    pub fn open(connect: bool) -> Result<Self> {
        let data: Value = serde_json::from_slice(
            &fs::read(store::home().join("userdata/server-runtime.json"))
                .context("Open T3 Code first.")?,
        )?;
        let origin = local(field(&data, "origin")?)?;
        ensure!(
            store::running(serde_json::from_value(data["pid"].clone())?),
            "Open T3 Code first."
        );
        let http = ureq::Agent::config_builder()
            .proxy(None)
            .max_redirects(0)
            .timeout_global(Some(Duration::from_secs(40)))
            .build()
            .into();
        let mut client = Self {
            origin,
            http,
            token: String::new(),
            session: None,
            version: None,
            sequence: 0,
        };
        let previous = store::read();
        client.token = if connect {
            pairing::connect(&client)?
        } else {
            previous
                .clone()
                .context("Connect from the ScreenAsk menu.")?
        };
        let hello=client.rpc("initialize",json!({"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"ScreenAsk","version":"2.0.0"}}))?;
        client.version = Some(field(&hello, "protocolVersion")?.into());
        client.rpc("notifications/initialized", json!({}))?;
        if connect {
            store::save(&client.token)?;
            if let Some(old) = previous.filter(|t| t != &client.token) {
                pairing::revoke(&client, &old);
            }
        }
        Ok(client)
    }
    fn rpc(&mut self, method: &str, params: Value) -> Result<Value> {
        self.sequence += 1;
        let notification = method == "notifications/initialized";
        let mut msg = json!({"jsonrpc":"2.0","method":method,"params":params});
        if !notification {
            msg["id"] = self.sequence.into();
        }
        let mut req = self
            .http
            .post(self.origin.join("mcp")?.as_str())
            .header("Authorization", format!("Bearer {}", self.token))
            .header("Accept", "application/json, text/event-stream");
        if let Some(id) = &self.session {
            req = req.header("Mcp-Session-Id", id);
        }
        if let Some(v) = &self.version {
            req = req.header("MCP-Protocol-Version", v);
        }
        let mut reply = req.send_json(msg)?;
        ensure!(reply.status().is_success(), "Unexpected redirect.");
        if method == "initialize" {
            self.session = reply
                .headers()
                .get("Mcp-Session-Id")
                .map(|id| id.to_str().map(String::from))
                .transpose()?;
        }
        if notification {
            return Ok(Value::Null);
        }
        let sse = reply
            .headers()
            .get("content-type")
            .and_then(|s| s.to_str().ok())
            .is_some_and(|s| s.starts_with("text/event-stream"));
        decode(&reply.body_mut().read_to_string()?, sse, self.sequence)
    }
    pub(super) fn call(&mut self, name: &str, args: Value) -> Result<Value> {
        let result = self.rpc("tools/call", json!({"name":name,"arguments":args}))?;
        ensure!(
            result["isError"] != true,
            "T3 couldn’t complete {name}. Check the connection and project permissions."
        );
        Ok(result)
    }
    pub(super) fn tool(&mut self, name: &str, args: Value) -> Result<Value> {
        let result = self.call(name, args)?;
        if !result["structuredContent"].is_null() {
            return Ok(result["structuredContent"].clone());
        }
        Ok(serde_json::from_str(field(&result["content"][0], "text")?)?)
    }
    pub(super) fn upload(&self, path: &str, bytes: &[u8]) -> Result<()> {
        let reply = self
            .http
            .post(upload_url(&self.origin, path)?.as_str())
            .header("Authorization", format!("Bearer {}", self.token))
            .header("Content-Type", "image/png")
            .send(bytes)?;
        ensure!(reply.status().is_success(), "Upload rejected.");
        Ok(())
    }
}

fn decode(raw: &str, sse: bool, id: u64) -> Result<Value> {
    let messages = if sse {
        raw.lines()
            .filter_map(|l| l.strip_prefix("data:"))
            .map(str::trim)
            .collect::<Vec<_>>()
    } else {
        vec![raw]
    };
    for line in messages.into_iter().filter(|s| !s.is_empty()) {
        let mut value: Value = serde_json::from_str(line)?;
        if value["id"] == id {
            ensure!(
                value.get("error").is_none() && value.get("result").is_some(),
                "T3 rejected the request."
            );
            return Ok(value["result"].take());
        }
    }
    bail!("No matching reply from T3.")
}

#[cfg(test)]
mod routing;

#[cfg(any(test, feature = "perf"))]
mod fixture;
#[cfg(feature = "perf")]
pub use fixture::measure_delivery;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn local_only() {
        for bad in [
            "https://localhost",
            "http://127.0.0.1.evil.test",
            "http://x@localhost",
            "http://localhost/x",
            "http://10.0.0.1",
        ] {
            assert!(local(bad).is_err())
        }
        let origin = local("http://127.0.0.1:3773").unwrap();
        for bad in [
            "//example.com",
            "http://localhost:3773",
            "http://127.0.0.1:80",
            r"\\example.com",
        ] {
            assert!(upload_url(&origin, bad).is_err())
        }
        assert!(upload_url(&origin, "/upload/1").is_ok());
    }
    #[test]
    fn matches_json_and_events() {
        assert_eq!(decode(r#"{"id":1,"result":"ok"}"#, false, 1).unwrap(), "ok");
        assert_eq!(
            decode(
                "event: message\ndata: {\"id\":1}\n\ndata: {\"id\":2,\"result\":7}",
                true,
                2
            )
            .unwrap(),
            7
        );
        assert!(decode("{}", false, 1).is_err());
    }
}
