// The only test in its binary: tracing caches callsite interest process-wide, so parallel
// tests racing a thread-local subscriber can hide the logs this test checks.
mod support;

use akari_core::model::Snowflake;
use serde_json::{Value, json};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use crate::support::gateway::{Logs, WAIT, send};
use crate::support::online_account;

const DM: u64 = 300_000_000_000_000_010;
const STRANGER: &str = "100000000000000002";

// A refused scan names its error's kind, never what Discord sent (a captcha's fields here).
#[tokio::test]
async fn a_refused_scan_logs_its_kind_not_discords_answer() {
    let logs = Logs::capture();
    let server = MockServer::builder().start().await;
    Mock::given(method("PATCH"))
        .and(path(format!("/api/v9/channels/{DM}/explicit-media")))
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({
            "captcha_key": ["captcha-required"],
            "captcha_sitekey": "leak-sitekey",
            "captcha_service": "hcaptcha",
            "captcha_rqdata": "leak-rqdata",
            "captcha_rqtoken": "leak-rqtoken",
        })))
        .mount(&server)
        .await;
    let (account, _subscription, mut ws) = online_account(
        &format!("{}/api/v9/", server.uri()),
        "scan-log-test-token.secret",
        1,
    )
    .await;
    account.view_channel(Snowflake::new(DM));
    let mut message: Value = serde_json::from_str(include_str!("fixtures/message_create.json"))
        .unwrap_or_else(|err| panic!("{err}"));
    message["channel_id"] = DM.to_string().into();
    message["author"]["id"] = STRANGER.into();
    if let Some(fields) = message.as_object_mut() {
        fields.remove("guild_id");
        fields.remove("member");
    }
    message["attachments"] = json!([{
        "id": "600000000000000001", "filename": "photo.png", "size": 1000,
        "url": "https://cdn.discordapp.com/attachments/1/2/photo.png",
        "proxy_url": "https://media.discordapp.net/attachments/1/2/photo.png",
        "width": 640, "height": 480,
    }]);
    send(
        &mut ws,
        json!({"op": 0, "s": 2, "t": "MESSAGE_CREATE", "d": message}),
    )
    .await;

    let line = logs.wait_for("explicit media scan not asked", WAIT).await;
    account.close();

    assert!(line.contains("captcha_required"), "{line}");
    let text = logs.text();
    assert!(!text.contains("leak-"), "{text}");
}
