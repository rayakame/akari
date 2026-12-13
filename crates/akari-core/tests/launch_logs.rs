// The only test in its binary: tracing caches callsite interest process-wide, so parallel
// tests racing a thread-local subscriber can hide the logs this test checks.
mod support;

use crate::support::gateway::Logs;
use crate::support::online_account;

#[tokio::test]
async fn a_connect_logs_its_milestones_with_durations_only() {
    let logs = Logs::capture();
    let (account, _subscription, _ws) = online_account(
        "http://127.0.0.1:9/api/v9/",
        "launch-log-test-token.secret",
        1,
    )
    .await;
    account.close();

    let text = logs.text();
    let line = |name: &str| {
        text.lines()
            .find(|line| line.contains(name))
            .unwrap_or_else(|| panic!("no {name:?} log: {text}"))
            .to_owned()
    };
    for (name, field) in [
        ("gateway connected", "connect_ms="),
        ("READY received", "after_connect_ms="),
        ("READY applied", "convert_ms="),
    ] {
        let line = line(name);
        assert!(line.contains("INFO"), "{line}");
        assert!(line.contains(field), "{line}");
    }
    assert!(!text.contains("launch-log-test-token"), "{text}");
    assert!(!text.contains("100000000000000001"), "{text}");
}
