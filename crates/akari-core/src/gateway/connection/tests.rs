use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use serde_json::json;
use tokio::time::{Instant, timeout};

use super::fake::{FakeConnection, FakeGateway, WAIT, client, client_for, timing};
use super::*;
use crate::gateway::{GatewayCommand, PresenceStatus};

const TOKEN: &str = "gateway-test-token.secret";
const SESSION: &str = "session-1";

fn start(fake: &FakeGateway) -> Gateway {
    let gateway = Gateway::start(client(fake), Token::new(TOKEN.to_owned()), timing()).unwrap();
    gateway.connect().unwrap();
    gateway
}

async fn next(gateway: &Gateway) -> ConnectionEvent {
    timeout(WAIT, gateway.next())
        .await
        .expect("no event")
        .expect("the gateway ended")
}

async fn next_error(gateway: &Gateway) -> GatewayError {
    match timeout(WAIT, gateway.next()).await.expect("no event") {
        Err(err) => err,
        Ok(event) => panic!("expected an error, got {event:?}"),
    }
}

async fn connected(fake: &mut FakeGateway, gateway: &Gateway, interval: u64) -> FakeConnection {
    let mut connection = fake.accept().await;
    let identify = connection.handshake(interval).await;
    assert_eq!(identify["op"], 2);
    connection.ready(1, SESSION, &fake.resume_url()).await;
    assert!(matches!(
        next(gateway).await,
        ConnectionEvent::Dispatch(DispatchEvent::Ready(_))
    ));
    connection
}

fn last_heartbeat(connection: &FakeConnection) -> Option<&serde_json::Value> {
    connection.heartbeats.last().map(|(_, seq)| seq)
}

#[tokio::test]
async fn identify_presents_the_same_client_as_rest() {
    let mut fake = FakeGateway::start().await;
    let client = client(&fake);
    let gateway = Gateway::start(client.clone(), Token::new(TOKEN.to_owned()), timing()).unwrap();
    gateway.connect().unwrap();

    let mut connection = fake.accept().await;

    assert_eq!(connection.uri, "/?v=9&encoding=json&compress=zstd-stream");
    assert_eq!(
        connection.header("user-agent"),
        Some(client.properties().browser_user_agent.as_str())
    );
    assert_eq!(connection.header("origin"), Some("https://discord.com"));
    let identify = connection.handshake(60_000).await;
    assert_eq!(identify["op"], 2);
    assert_eq!(identify["d"]["token"], TOKEN);
    let mut shared = identify["d"]["properties"].clone();
    let shared = shared.as_object_mut().unwrap();
    for identify_only in ["is_fast_connect", "gateway_connect_reasons"] {
        assert!(shared.remove(identify_only).is_some(), "{identify_only}");
    }
    assert_eq!(
        serde_json::Value::Object(shared.clone()),
        serde_json::to_value(client.properties()).unwrap()
    );
    assert_eq!(identify["d"]["capabilities"], 22269);
}

#[tokio::test]
async fn identify_names_the_app_state_the_host_reported() {
    let mut fake = FakeGateway::start().await;
    let client = client(&fake);
    let gateway = Gateway::start(client.clone(), Token::new(TOKEN.to_owned()), timing()).unwrap();
    gateway.connect().unwrap();

    client.set_app_focused(false);
    let mut connection = fake.accept().await;
    let identify = connection.handshake(60_000).await;
    connection.ready(1, SESSION, &fake.resume_url()).await;
    next(&gateway).await;
    client.set_app_focused(true);
    connection.send(json!({"op": 9, "d": false})).await;
    let again = fake.accept().await.handshake(60_000).await;

    assert_eq!(identify["d"]["properties"]["client_app_state"], "unfocused");
    assert_eq!(again["d"]["properties"]["client_app_state"], "focused");
}

#[tokio::test]
async fn heartbeats_carry_the_last_sequence() {
    let mut fake = FakeGateway::start().await;
    let gateway = start(&fake);
    let mut connection = connected(&mut fake, &gateway, 60_000).await;
    connection.dispatch(2, "TYPING_START").await;
    next(&gateway).await;

    connection.send(json!({"op": 1, "d": null})).await;

    connection
        .pump_until(WAIT, |connection, _| {
            last_heartbeat(connection) == Some(&json!(2))
        })
        .await;
}

#[tokio::test]
async fn an_unread_consumer_never_stalls_the_connection() {
    let mut fake = FakeGateway::start().await;
    let gateway = start(&fake);
    let mut connection = fake.accept().await;
    connection.handshake(2000).await;
    connection.ready(1, SESSION, &fake.resume_url()).await;
    for seq in 2..=501 {
        connection.dispatch(seq, "TYPING_START").await;
    }

    connection
        .pump_until(Duration::from_secs(20), |connection, _| {
            last_heartbeat(connection) == Some(&json!(501))
        })
        .await;
    let before = connection.heartbeats.len();
    let unexpected = connection.pump(Duration::from_millis(6500)).await;

    assert!(unexpected.is_empty(), "{unexpected:?}");
    assert_eq!(connection.close_code, None);
    assert!(connection.heartbeats.len() >= before + 2);
    assert_eq!(gateway.buffered.load(Ordering::Relaxed), 501);
    assert!(matches!(
        next(&gateway).await,
        ConnectionEvent::Dispatch(DispatchEvent::Ready(_))
    ));
    for _ in 2..=501 {
        assert!(matches!(
            next(&gateway).await,
            ConnectionEvent::Dispatch(DispatchEvent::Other(name)) if name == "TYPING_START"
        ));
    }
    assert_eq!(gateway.buffered.load(Ordering::Relaxed), 0);
}

#[tokio::test]
async fn heartbeat_requests_are_answered_at_once() {
    let mut fake = FakeGateway::start().await;
    let gateway = start(&fake);
    let mut connection = connected(&mut fake, &gateway, 600_000).await;
    let before = connection.heartbeats.len();

    connection.send(json!({"op": 1, "d": null})).await;

    connection
        .pump_until(WAIT, |connection, _| connection.heartbeats.len() > before)
        .await;
}

#[tokio::test]
async fn close_ends_the_session() {
    let mut fake = FakeGateway::start().await;
    let gateway = start(&fake);
    let mut connection = connected(&mut fake, &gateway, 60_000).await;

    gateway.close();

    assert_eq!(connection.client_close_code().await, Some(1000));
    assert!(matches!(next_error(&gateway).await, GatewayError::Closed));
    assert!(matches!(gateway.connect(), Err(GatewayError::Closed)));
    assert!(fake.quiet_for(Duration::from_millis(200)).await);
}

#[tokio::test]
async fn dropping_the_gateway_ends_the_session() {
    let mut fake = FakeGateway::start().await;
    let gateway = start(&fake);
    let mut connection = connected(&mut fake, &gateway, 60_000).await;

    drop(gateway);

    assert_eq!(connection.client_close_code().await, Some(1000));
    assert!(fake.quiet_for(Duration::from_millis(200)).await);
}

#[tokio::test]
async fn text_frames_decode_like_compressed_ones() {
    let mut fake = FakeGateway::start().await;
    let gateway = start(&fake);
    let mut connection = fake.accept().await;
    connection.send_text_frames();

    connection.handshake(60_000).await;
    connection.ready(1, SESSION, &fake.resume_url()).await;

    assert!(matches!(
        next(&gateway).await,
        ConnectionEvent::Dispatch(DispatchEvent::Ready(_))
    ));
}

#[tokio::test]
async fn disconnect_keeps_the_session_for_the_next_connect() {
    let mut fake = FakeGateway::start().await;
    let gateway = start(&fake);
    let mut connection = connected(&mut fake, &gateway, 60_000).await;
    connection.dispatch(7, "TYPING_START").await;
    next(&gateway).await;

    gateway.disconnect();

    assert_eq!(connection.client_close_code().await, Some(4000));
    assert!(fake.quiet_for(Duration::from_millis(200)).await);
    gateway.connect().unwrap();
    let mut resumed = fake.accept().await;
    assert!(resumed.uri.starts_with("/resume?"), "{}", resumed.uri);
    assert_eq!(
        resumed.handshake(60_000).await,
        json!({"op": 6, "d": {"token": TOKEN, "session_id": SESSION, "seq": 7}})
    );
}

#[tokio::test]
async fn a_reconnect_request_resumes_on_the_resume_url() {
    let mut fake = FakeGateway::start().await;
    let gateway = start(&fake);
    let mut connection = connected(&mut fake, &gateway, 60_000).await;
    connection.dispatch(5, "TYPING_START").await;

    connection.send(json!({"op": 7, "d": null})).await;
    connection.dispatch(6, "TYPING_START").await;

    assert_eq!(connection.client_close_code().await, Some(4000));
    let mut resumed = fake.accept().await;
    assert!(resumed.uri.starts_with("/resume?"), "{}", resumed.uri);
    assert_eq!(resumed.handshake(60_000).await["d"]["seq"], 5);
    assert!(matches!(
        next(&gateway).await,
        ConnectionEvent::Dispatch(DispatchEvent::Other(_))
    ));
    assert!(matches!(
        next(&gateway).await,
        ConnectionEvent::Reconnecting {
            resume: true,
            reason: DisconnectReason::Requested,
            ..
        }
    ));
    resumed
        .send(json!({"op": 0, "s": 6, "t": "RESUMED", "d": {"_trace": []}}))
        .await;
    assert!(matches!(
        next(&gateway).await,
        ConnectionEvent::Dispatch(DispatchEvent::Resumed)
    ));
}

#[test]
fn a_gateway_needs_a_runtime() {
    let client = client_for("ws://127.0.0.1:9/".to_owned());

    let result = client.gateway(Token::new(TOKEN.to_owned()));

    assert!(matches!(result, Err(GatewayError::NoRuntime)));
}

#[tokio::test]
async fn an_invalid_session_starts_over_on_the_gateway_url() {
    let mut fake = FakeGateway::start().await;
    let gateway = start(&fake);
    let mut connection = connected(&mut fake, &gateway, 60_000).await;

    connection.send(json!({"op": 9, "d": false})).await;

    assert_eq!(connection.client_close_code().await, Some(4000));
    let mut fresh = fake.accept().await;
    assert!(fresh.uri.starts_with("/?"), "{}", fresh.uri);
    assert_eq!(fresh.handshake(60_000).await["op"], 2);
    match next(&gateway).await {
        ConnectionEvent::Reconnecting {
            resume,
            delay,
            reason,
        } => {
            assert!(!resume);
            assert!(delay >= Duration::from_millis(10), "{delay:?}");
            assert!(matches!(reason, DisconnectReason::InvalidSession));
        }
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn a_resumable_invalid_session_resumes() {
    let mut fake = FakeGateway::start().await;
    let gateway = start(&fake);
    let mut connection = connected(&mut fake, &gateway, 60_000).await;

    connection.send(json!({"op": 9, "d": true})).await;

    assert_eq!(connection.client_close_code().await, Some(4000));
    let mut resumed = fake.accept().await;
    assert!(resumed.uri.starts_with("/resume?"), "{}", resumed.uri);
    assert_eq!(resumed.handshake(60_000).await["op"], 6);
}

#[tokio::test]
async fn session_close_codes_start_over_and_others_resume() {
    for (code, op, path) in [(4009, 2, "/?"), (4007, 2, "/?"), (4000, 6, "/resume?")] {
        let mut fake = FakeGateway::start().await;
        let gateway = start(&fake);
        let mut connection = connected(&mut fake, &gateway, 60_000).await;

        connection.close(code).await;

        let mut next_connection = fake.accept().await;
        assert!(
            next_connection.uri.starts_with(path),
            "{code}: {}",
            next_connection.uri
        );
        assert_eq!(next_connection.handshake(60_000).await["op"], op, "{code}");
    }
}

#[tokio::test]
async fn a_rejected_token_ends_the_gateway() {
    let mut fake = FakeGateway::start().await;
    let gateway = start(&fake);
    let mut connection = fake.accept().await;
    connection.handshake(60_000).await;

    connection.close(4004).await;

    assert!(matches!(
        next_error(&gateway).await,
        GatewayError::AuthenticationFailed
    ));
    assert!(matches!(next_error(&gateway).await, GatewayError::Closed));
    assert!(fake.quiet_for(Duration::from_millis(300)).await);
    assert!(matches!(gateway.connect(), Err(GatewayError::Closed)));
}

#[tokio::test]
async fn a_refused_connection_ends_the_gateway() {
    let mut fake = FakeGateway::start().await;
    let gateway = start(&fake);
    let mut connection = fake.accept().await;
    connection.handshake(60_000).await;

    connection.close(4014).await;

    assert!(matches!(
        next_error(&gateway).await,
        GatewayError::Rejected { code: 4014 }
    ));
    assert!(fake.quiet_for(Duration::from_millis(300)).await);
}

#[tokio::test]
async fn too_many_sessions_keeps_trying_with_backoff() {
    let mut fake = FakeGateway::start().await;
    let gateway = start(&fake);

    for _ in 0..3 {
        let mut connection = fake.accept().await;
        assert_eq!(connection.handshake(60_000).await["op"], 2);
        connection.close(4015).await;
        match next(&gateway).await {
            ConnectionEvent::Reconnecting { delay, reason, .. } => {
                assert!(delay <= timing().retry_max, "{delay:?}");
                assert!(matches!(
                    reason,
                    DisconnectReason::ClosedByDiscord { code: 4015 }
                ));
            }
            other => panic!("{other:?}"),
        }
    }
    let mut connection = fake.accept().await;
    connection.handshake(60_000).await;
    connection.ready(1, SESSION, &fake.resume_url()).await;
    assert!(matches!(
        next(&gateway).await,
        ConnectionEvent::Dispatch(DispatchEvent::Ready(_))
    ));
}

#[tokio::test]
async fn a_session_silent_for_over_three_minutes_starts_over() {
    let mut fake = FakeGateway::start().await;
    let gateway = start(&fake);
    let mut connection = connected(&mut fake, &gateway, 60_000).await;
    connection.ack = false;

    gateway.advance_wall_clock(Duration::from_secs(181));
    connection.close(4000).await;

    let mut fresh = fake.accept().await;
    assert!(fresh.uri.starts_with("/?"), "{}", fresh.uri);
    assert_eq!(fresh.handshake(60_000).await["op"], 2);
    assert!(matches!(
        next(&gateway).await,
        ConnectionEvent::Reconnecting { resume: false, .. }
    ));
}

#[tokio::test]
async fn a_session_that_goes_silent_while_connecting_starts_over() {
    let mut fake = FakeGateway::start().await;
    let gateway = start(&fake);
    let mut connection = connected(&mut fake, &gateway, 60_000).await;
    connection.ack = false;
    connection.close(4000).await;
    let mut slow = fake.accept().await;

    gateway.advance_wall_clock(Duration::from_secs(181));

    assert_eq!(slow.handshake(60_000).await["op"], 2);
}

async fn reconnect_after_a_disconnect(silence: Duration) -> (Gateway, FakeConnection) {
    let mut fake = FakeGateway::start().await;
    let gateway = start(&fake);
    let mut connection = connected(&mut fake, &gateway, 60_000).await;
    connection.ack = false;
    gateway.disconnect();
    assert_eq!(connection.client_close_code().await, Some(4000));

    gateway.advance_wall_clock(silence);
    gateway.connect().unwrap();

    let next_connection = fake.accept().await;
    (gateway, next_connection)
}

#[tokio::test]
async fn connecting_after_a_long_disconnect_starts_over() {
    let (_gateway, mut fresh) = reconnect_after_a_disconnect(Duration::from_secs(181)).await;

    assert!(fresh.uri.starts_with("/?"), "{}", fresh.uri);
    assert_eq!(fresh.handshake(60_000).await["op"], 2);
}

#[tokio::test]
async fn connecting_after_a_short_disconnect_resumes() {
    let (_gateway, mut resumed) = reconnect_after_a_disconnect(Duration::from_secs(120)).await;

    assert!(resumed.uri.starts_with("/resume?"), "{}", resumed.uri);
    assert_eq!(resumed.handshake(60_000).await["op"], 6);
}

#[tokio::test]
async fn an_acknowledged_heartbeat_keeps_the_session_resumable() {
    let mut fake = FakeGateway::start().await;
    let gateway = start(&fake);
    let mut connection = connected(&mut fake, &gateway, 60_000).await;
    gateway.advance_wall_clock(Duration::from_secs(120));
    let before = connection.heartbeats.len();

    connection.send(json!({"op": 1, "d": null})).await;
    connection
        .pump_until(WAIT, |connection, _| connection.heartbeats.len() > before)
        .await;
    gateway.advance_wall_clock(Duration::from_secs(120));
    connection.close(4000).await;

    let mut resumed = fake.accept().await;
    assert!(resumed.uri.starts_with("/resume?"), "{}", resumed.uri);
    assert_eq!(resumed.handshake(60_000).await["op"], 6);
    assert!(matches!(
        next(&gateway).await,
        ConnectionEvent::Reconnecting { resume: true, .. }
    ));
}

#[tokio::test]
async fn a_ready_that_fails_to_decode_ends_the_gateway() {
    let mut fake = FakeGateway::start().await;
    let gateway = start(&fake);
    let mut connection = fake.accept().await;
    connection.handshake(60_000).await;
    let mut ready: serde_json::Value =
        serde_json::from_str(include_str!("../../../tests/fixtures/ready.json")).unwrap();
    ready["d"]["user"]["id"] = serde_json::Value::Null;

    connection.send(ready).await;

    assert!(matches!(
        next_error(&gateway).await,
        GatewayError::InvalidReady(_)
    ));
    assert_eq!(connection.client_close_code().await, Some(1000));
    assert!(fake.quiet_for(Duration::from_millis(300)).await);
}

#[tokio::test]
async fn an_unacknowledged_heartbeat_reconnects_and_resumes() {
    let mut fake = FakeGateway::start().await;
    let gateway = start(&fake);
    let mut connection = connected(&mut fake, &gateway, 50).await;

    connection.ack = false;

    assert_eq!(connection.client_close_code().await, Some(4000));
    let mut resumed = fake.accept().await;
    assert_eq!(resumed.handshake(60_000).await["op"], 6);
    assert!(matches!(
        next(&gateway).await,
        ConnectionEvent::Reconnecting {
            reason: DisconnectReason::Zombie,
            ..
        }
    ));
}

fn start_with(fake: &FakeGateway, timing: Timing) -> Gateway {
    let gateway = Gateway::start(client(fake), Token::new(TOKEN.to_owned()), timing).unwrap();
    gateway.connect().unwrap();
    gateway
}

fn presence(status: PresenceStatus) -> GatewayCommand {
    GatewayCommand::UpdatePresence { status }
}

#[tokio::test]
async fn commands_fail_fast_without_a_session() {
    let mut fake = FakeGateway::start().await;
    let gateway = Gateway::start(client(&fake), Token::new(TOKEN.to_owned()), timing()).unwrap();
    let quick = Duration::from_secs(1);
    let online = || gateway.send(presence(PresenceStatus::Online));

    assert_eq!(
        timeout(quick, online()).await.unwrap(),
        Err(SendError::NotConnected)
    );
    gateway.connect().unwrap();
    let mut connection = fake.accept().await;
    assert_eq!(
        timeout(quick, online()).await.unwrap(),
        Err(SendError::NotConnected)
    );
    connection.handshake(60_000).await;
    connection.ready(1, SESSION, &fake.resume_url()).await;
    next(&gateway).await;
    gateway.disconnect();
    assert_eq!(connection.client_close_code().await, Some(4000));
    assert_eq!(
        timeout(quick, online()).await.unwrap(),
        Err(SendError::NotConnected)
    );
}

#[tokio::test]
async fn a_presence_update_reaches_discord() {
    let mut fake = FakeGateway::start().await;
    let gateway = start(&fake);
    let mut connection = connected(&mut fake, &gateway, 60_000).await;

    gateway
        .send(presence(PresenceStatus::DoNotDisturb))
        .await
        .unwrap();

    assert_eq!(
        connection.recv().await,
        Some(json!({"op": 3, "d": {"since": 0, "activities": [], "status": "dnd", "afk": false}}))
    );
}

#[tokio::test]
async fn commands_are_written_in_order() {
    let mut fake = FakeGateway::start().await;
    let gateway = start(&fake);
    let mut connection = connected(&mut fake, &gateway, 60_000).await;

    for n in 0..3 {
        gateway
            .send_payload(json!({"op": 99, "d": n}).to_string())
            .await
            .unwrap();
    }

    for n in 0..3 {
        assert_eq!(connection.recv().await, Some(json!({"op": 99, "d": n})));
    }
}

#[tokio::test]
async fn oversized_commands_are_refused() {
    let fake = FakeGateway::start().await;
    let gateway = start(&fake);

    let result = gateway.send_payload("x".repeat(15 * 1024 + 1)).await;

    assert_eq!(result, Err(SendError::TooLarge));
}

#[tokio::test]
async fn sends_after_close_fail() {
    let mut fake = FakeGateway::start().await;
    let gateway = start(&fake);
    let mut connection = connected(&mut fake, &gateway, 60_000).await;
    gateway.close();
    connection.client_close_code().await;
    next_error(&gateway).await;

    assert_eq!(
        gateway.send(presence(PresenceStatus::Idle)).await,
        Err(SendError::Closed)
    );
}

#[tokio::test]
async fn the_rate_limit_leaves_room_for_heartbeats() {
    let mut fake = FakeGateway::start().await;
    let window = Duration::from_secs(4);
    let interval = Duration::from_secs(2);
    let gateway = Arc::new(start_with(
        &fake,
        Timing {
            rate_window: window,
            ..timing()
        },
    ));
    let mut connection = connected(&mut fake, &gateway, 2000).await;
    let sender = gateway.clone();
    let sends = tokio::spawn(async move {
        for n in 0..130 {
            sender
                .send_payload(json!({"op": 99, "d": n}).to_string())
                .await
                .unwrap();
        }
    });

    let commands = connection
        .pump_until(Duration::from_secs(30), |_, payloads| payloads.len() == 130)
        .await;
    sends.await.unwrap();

    assert_eq!(connection.close_code, None);
    let numbers: Vec<_> = commands
        .iter()
        .map(|command| command["d"].clone())
        .collect();
    assert_eq!(numbers, (0..130).map(|n| json!(n)).collect::<Vec<_>>());
    let writes: Vec<(Instant, i64)> = gateway
        .writes
        .lock()
        .unwrap()
        .iter()
        .map(|(at, payload)| {
            let payload: serde_json::Value = serde_json::from_str(payload).unwrap();
            (*at, payload["op"].as_i64().unwrap())
        })
        .collect();
    for (index, (start, _)) in writes.iter().enumerate() {
        let in_window = writes[index..]
            .iter()
            .take_while(|(at, _)| *at < *start + window)
            .count();
        assert!(in_window <= 120, "{in_window} writes within one window");
    }
    let command_times: Vec<Instant> = writes
        .iter()
        .filter(|(_, op)| *op == 99)
        .map(|(at, _)| *at)
        .collect();
    let (held_from, held_until) = command_times
        .windows(2)
        .map(|pair| (pair[0], pair[1]))
        .max_by_key(|(from, until)| *until - *from)
        .unwrap();
    assert!(
        held_until - held_from >= interval,
        "the commands were never held back"
    );
    assert!(
        writes
            .iter()
            .any(|(at, op)| *op == 1 && (held_from..held_until).contains(at)),
        "no heartbeat while commands were held back"
    );
}

#[cfg(feature = "capture")]
#[tokio::test]
async fn an_armed_capture_delivers_the_raw_ready_first() {
    let mut fake = FakeGateway::start().await;
    let gateway = start(&fake);
    gateway.capture_next_ready();
    let mut connection = fake.accept().await;
    connection.handshake(60_000).await;

    connection.ready(1, SESSION, &fake.resume_url()).await;

    match next(&gateway).await {
        ConnectionEvent::CapturedReady(raw) => {
            let raw: serde_json::Value = serde_json::from_slice(&raw).unwrap();
            assert_eq!(raw["t"], "READY");
            assert_eq!(raw["d"]["session_id"], SESSION);
        }
        other => panic!("{other:?}"),
    }
    assert!(matches!(
        next(&gateway).await,
        ConnectionEvent::Dispatch(DispatchEvent::Ready(_))
    ));
}

#[cfg(feature = "capture")]
#[tokio::test]
async fn a_capture_keeps_a_ready_that_fails_to_decode() {
    let mut fake = FakeGateway::start().await;
    let gateway = start(&fake);
    gateway.capture_next_ready();
    let mut connection = fake.accept().await;
    connection.handshake(60_000).await;
    let mut ready: serde_json::Value =
        serde_json::from_str(include_str!("../../../tests/fixtures/ready.json")).unwrap();
    ready["d"]["user"]["id"] = serde_json::Value::Null;

    connection.send(ready).await;

    assert!(matches!(
        next(&gateway).await,
        ConnectionEvent::CapturedReady(_)
    ));
    assert!(matches!(
        next_error(&gateway).await,
        GatewayError::InvalidReady(_)
    ));
}

#[tokio::test]
async fn commands_fail_fast_during_the_close_handshake() {
    let mut fake = FakeGateway::start().await;
    let slow_close = Timing {
        close_timeout: Duration::from_secs(10),
        ..timing()
    };
    let gateway = start_with(&fake, slow_close);
    let _silent = connected(&mut fake, &gateway, 60_000).await;

    gateway.disconnect();
    let result = timeout(
        Duration::from_secs(2),
        gateway.send(presence(PresenceStatus::Online)),
    )
    .await;

    assert_eq!(result, Ok(Err(SendError::NotConnected)));
}

#[cfg(feature = "capture")]
#[test]
fn a_captured_ready_debugs_as_its_size() {
    let raw = br#"{"d":{"analytics_token":"secret-analytics"}}"#.to_vec();
    let size = raw.len();

    let debug = format!("{:?}", ConnectionEvent::CapturedReady(raw));

    assert_eq!(debug, format!("CapturedReady(<{size} bytes>)"));
}

async fn unreachable_url() -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    drop(listener);
    format!("ws://{address}/resume")
}

#[tokio::test]
async fn an_unreachable_resume_url_falls_back_to_the_gateway() {
    let mut fake = FakeGateway::start().await;
    let gateway = start(&fake);
    let mut connection = fake.accept().await;
    connection.handshake(60_000).await;
    connection.ready(1, SESSION, &unreachable_url().await).await;
    next(&gateway).await;
    connection.dispatch(4, "TYPING_START").await;
    next(&gateway).await;

    connection.send(json!({"op": 7, "d": null})).await;

    assert_eq!(connection.client_close_code().await, Some(4000));
    let mut fallback = fake.accept().await;
    assert!(fallback.uri.starts_with("/?"), "{}", fallback.uri);
    assert_eq!(
        fallback.handshake(60_000).await,
        json!({"op": 6, "d": {"token": TOKEN, "session_id": SESSION, "seq": 4}})
    );
}

#[tokio::test]
async fn reconnecting_after_disconnect_still_waits_out_an_invalid_session() {
    let mut fake = FakeGateway::start().await;
    let wait = Duration::from_secs(1);
    let gateway = start_with(
        &fake,
        Timing {
            invalid_session_min: wait,
            invalid_session_max: wait,
            ..timing()
        },
    );
    let mut connection = connected(&mut fake, &gateway, 60_000).await;

    let sent = Instant::now();
    connection.send(json!({"op": 9, "d": false})).await;
    assert!(matches!(
        next(&gateway).await,
        ConnectionEvent::Reconnecting { .. }
    ));
    gateway.disconnect();
    tokio::time::sleep(Duration::from_millis(100)).await;
    gateway.connect().unwrap();

    fake.accept().await;
    assert!(sent.elapsed() >= wait, "{:?}", sent.elapsed());
}

fn slow_close() -> Timing {
    Timing {
        close_timeout: Duration::from_secs(60),
        ..timing()
    }
}

#[tokio::test]
async fn sends_after_close_fail_during_the_close_handshake() {
    let mut fake = FakeGateway::start().await;
    let gateway = start_with(&fake, slow_close());
    let _silent = connected(&mut fake, &gateway, 60_000).await;

    gateway.close();
    let result = timeout(
        Duration::from_secs(10),
        gateway.send(presence(PresenceStatus::Idle)),
    )
    .await;

    assert_eq!(result, Ok(Err(SendError::Closed)));
}

#[tokio::test]
async fn closing_during_a_reconnect_reports_no_reconnect() {
    let mut fake = FakeGateway::start().await;
    let gateway = start_with(&fake, slow_close());
    let mut connection = connected(&mut fake, &gateway, 60_000).await;

    connection.send(json!({"op": 7, "d": null})).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    gateway.close();

    let events = timeout(Duration::from_secs(10), async {
        let mut events = Vec::new();
        while let Ok(event) = gateway.next().await {
            events.push(event);
        }
        events
    })
    .await
    .expect("close() didn't end the gateway");
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, ConnectionEvent::Reconnecting { .. })),
        "{events:?}"
    );
    assert!(fake.quiet_for(Duration::from_millis(300)).await);
}

#[tokio::test]
async fn a_peer_that_stops_reading_cannot_stall_the_connection() {
    let mut fake = FakeGateway::start().await;
    let gateway = Arc::new(start_with(
        &fake,
        Timing {
            write_timeout: Duration::from_millis(500),
            rate_window: Duration::from_millis(50),
            ..timing()
        },
    ));
    let _stalled = connected(&mut fake, &gateway, 60_000).await;
    let sender = gateway.clone();
    tokio::spawn(async move {
        let filler = "x".repeat(14 * 1024);
        while sender
            .send_payload(json!({"op": 99, "d": filler}).to_string())
            .await
            .is_ok()
        {}
    });

    let event = timeout(Duration::from_secs(10), gateway.next())
        .await
        .expect("a blocked write stalled the connection");

    assert!(
        matches!(
            &event,
            Ok(ConnectionEvent::Reconnecting {
                reason: DisconnectReason::Transport(err),
                ..
            }) if err.kind() == crate::TransportErrorKind::Timeout
        ),
        "{event:?}"
    );
}

#[tokio::test]
async fn a_socket_dropped_without_a_close_frame_is_lost_and_resumed() {
    let mut fake = FakeGateway::start().await;
    let gateway = start(&fake);
    let connection = connected(&mut fake, &gateway, 60_000).await;

    drop(connection);

    let event = next(&gateway).await;
    assert!(
        matches!(
            &event,
            ConnectionEvent::Reconnecting {
                reason: DisconnectReason::Transport(err),
                ..
            } if err.kind() == crate::TransportErrorKind::Protocol
        ),
        "{event:?}"
    );
    let mut resumed = fake.accept().await;
    assert!(resumed.uri.starts_with("/resume?"), "{}", resumed.uri);
    assert_eq!(resumed.handshake(60_000).await["op"], 6);
}
