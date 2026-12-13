use crate::{
    rpc::{Client, field},
    store,
};
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as BASE64};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    process::Command,
    time::{Duration, Instant},
};
use url::Url;
use uuid::Uuid;

const CALLBACK: &str = "http://127.0.0.1:39753/oauth/callback";

fn credential() -> Result<String> {
    let cli = store::home()
        .join("bin")
        .join(if cfg!(windows) { "t3.cmd" } else { "t3" });
    ensure!(cli.is_file(), "Open T3 Code to install its local CLI.");
    let mut cmd = Command::new(cli);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    use std::process::Stdio;
    let mut child = cmd
        .args([
            "auth",
            "pairing",
            "create",
            "--ttl",
            "1m",
            "--label",
            "ScreenAsk",
            "--scope",
            "orchestration:read",
            "--scope",
            "orchestration:operate",
            "--scope",
            "settings:write",
            "--scope",
            "source-control:write",
            "--json",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .stdin(Stdio::null())
        .spawn()?;
    let start = Instant::now();
    while child.try_wait()?.is_none() {
        if start.elapsed() > Duration::from_secs(15) {
            let _ = child.kill();
            let _ = child.wait();
            anyhow::bail!("Pairing timed out.")
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    let out = child.wait_with_output()?;
    ensure!(out.status.success(), "T3 couldn’t issue a pairing code.");
    Ok(field(&serde_json::from_slice(&out.stdout)?, "credential")?.into())
}

fn check_redirect(mut url: Url, state: &str, origin: &Url) -> Result<String> {
    let mut code = None;
    let mut matched = false;
    for (k, v) in url.query_pairs() {
        match k.as_ref() {
            "state" => {
                ensure!(!matched && v == state, "Pairing state mismatch.");
                matched = true;
            }
            "iss" => ensure!(Url::parse(&v)? == *origin, "Invalid issuer."),
            "code" => {
                ensure!(!v.is_empty() && code.is_none(), "Invalid code.");
                code = Some(v.into_owned());
            }
            _ => (),
        }
    }
    url.set_query(None);
    ensure!(
        url.as_str() == CALLBACK && matched,
        "Invalid pairing callback."
    );
    code.context("T3 declined pairing. Check Sharing & access.")
}

pub fn connect(client: &Client) -> Result<String> {
    let endpoint = client.origin.join("oauth/mcp/")?;
    let post = |route: &str, body: Value| -> Result<Value> {
        let mut response = client
            .http
            .post(endpoint.join(route)?.as_str())
            .send_json(body)?;
        ensure!(response.status().is_success(), "Pairing declined.");
        Ok(response.body_mut().read_json()?)
    };
    let registration = post(
        "register",
        json!({"client_name":"ScreenAsk","redirect_uris":[CALLBACK],"token_endpoint_auth_method":"none"}),
    )?;
    let id = field(&registration, "client_id")?;
    let resource = client.origin.join("mcp")?;
    let state = Uuid::new_v4().to_string();
    let verifier = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
    let auth = json!({"client_id":id,"redirect_uri":CALLBACK,"state":state,"resource":resource.as_str(),"response_type":"code","code_challenge_method":"S256","code_challenge":BASE64.encode(Sha256::digest(verifier.as_bytes()))});
    ensure!(
        post("approval", auth.clone())?["clientName"] == "ScreenAsk",
        "Unexpected registration."
    );
    let result = post(
        "decision",
        json!({"authorization":auth,"decision":{"_tag":"pairing-code","access":"full-access","code":credential()?}}),
    )?;
    let code = check_redirect(
        Url::parse(field(&result, "redirectTo")?)?,
        &state,
        &client.origin,
    )?;
    let mut reply = client
        .http
        .post(endpoint.join("token")?.as_str())
        .send_form([
            ("grant_type", "authorization_code"),
            ("code", &code),
            ("client_id", id),
            ("redirect_uri", CALLBACK),
            ("code_verifier", &verifier),
            ("resource", resource.as_str()),
        ])?;
    ensure!(reply.status().is_success(), "Connection declined.");
    Ok(field(&reply.body_mut().read_json()?, "access_token")?.into())
}

pub fn revoke(client: &Client, token: &str) {
    if let Ok(url) = client.origin.join("oauth/mcp/revoke") {
        let _ = client
            .http
            .post(url.as_str())
            .send_form([("token", token), ("token_type_hint", "access_token")]);
    }
}

#[test]
fn validates_callback() {
    let origin = Url::parse("http://localhost:3773").unwrap();
    let check = |s: &str| check_redirect(Url::parse(s).unwrap(), "abc", &origin);
    assert_eq!(
        check(&format!("{CALLBACK}?code=ok&state=abc")).unwrap(),
        "ok"
    );
    for extra in [
        "?code=x",
        "?state=abc&code=x&iss=http://evil.test",
        "?state=x&code=y",
        "?state=abc&code=x&code=y",
        "/other?state=abc&code=x",
    ] {
        assert!(check(&format!("{CALLBACK}{extra}")).is_err())
    }
}
