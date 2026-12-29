mod account;
mod acks;
mod badges;
mod cache;
mod client;
mod contents;
mod edits;
mod emoji;
mod expressions;
mod fake;
mod formatted;
mod forum;
mod images;
mod login;
mod mentions;
mod message_data;
mod messages;
mod notifications;
mod pins;
mod reactions;
mod replies;
mod settings;
mod support;
mod threads;

// akari-core's fake gateway helpers, shared instead of copied.
#[allow(dead_code)]
#[path = "../../../akari-core/tests/support/gateway.rs"]
mod gateway;
