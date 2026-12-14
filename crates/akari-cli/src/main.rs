// The no-unwrap rule covers library crates only.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod connect;
mod edits;
mod emoji;
mod host;
mod image;
mod keychain;
mod login;
mod mentions;
mod messages;
mod notifications;
mod pins;
mod reactions;
mod read_state;
mod session;

use std::borrow::Cow;
use std::error::Error;
use std::io::IsTerminal as _;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use akari_core::DiscordClient;
use akari_core::properties::{ClientBuild, ClientProperties};
use clap::{Args, Parser, Subcommand};
use tracing_subscriber::EnvFilter;
use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::util::SubscriberInitExt as _;

use crate::keychain::KeychainStore;
use crate::messages::SessionCommand;

/// Terminal test client for akari-core.
#[derive(Parser)]
#[command(version)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Log in and keep the token in the OS keychain.
    Login(LoginArgs),
    /// End the session on Discord and remove the stored token.
    Logout,
    /// Connect to the gateway with the stored login and print a summary of READY.
    Connect(ConnectArgs),
    /// Print what Discord sent and what Akari has for one channel's unread state, mentions,
    /// pins and threads: IDs, flags, counts and times, no names or message content.
    ReadState(ReadStateArgs),
    /// Get one image as the app would for a box of the given size, and say where it came
    /// from: its file, its pixels, and whether it was on disk already.
    Image(image::ImageArgs),
    /// Stay connected and print each notification Akari would show, worded as Discord words it
    /// (titles without their Unicode isolates, times in UTC), each channel's notifications
    /// going, and the Dock badge, until Ctrl+C.
    Notifications(notifications::NotificationsArgs),
    #[command(flatten)]
    Session(SessionCommand),
}

#[derive(Args)]
#[group(required = true, multiple = false)]
struct LoginArgs {
    /// Show a QR code to scan with the Discord mobile app.
    #[arg(long)]
    qr: bool,
    /// Log in with email or phone number and password.
    #[arg(long)]
    password: bool,
}

#[derive(Args)]
struct ConnectArgs {
    /// Stay connected and report reconnects until Ctrl+C.
    #[arg(long)]
    keep_open: bool,
    /// Save the raw READY payload to captures/. It contains personal data.
    #[arg(long)]
    capture: bool,
    /// Set this session's status after READY.
    #[arg(long, value_enum)]
    status: Option<connect::Status>,
}

#[derive(Args)]
struct ReadStateArgs {
    channel_id: u64,
    /// The app's disk cache file (`<user ID>.sqlite`) to compare with READY. Akari reads a
    /// copy; quit the app first.
    #[arg(long)]
    cache: Option<PathBuf>,
    /// Stay connected and print the channel's new and deleted messages, badge changes and
    /// pins dot changes until Ctrl+C.
    #[arg(long)]
    watch: bool,
}

#[tokio::main]
async fn main() -> ExitCode {
    log_subscriber(
        std::io::stderr,
        std::io::stderr().is_terminal(),
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("warn")),
    )
    .init();
    let cli = Cli::parse();

    let store = Arc::new(KeychainStore);
    let client = match client(store.clone()) {
        Ok(client) => client,
        Err(message) => {
            eprintln!("{message}");
            return ExitCode::FAILURE;
        }
    };
    match cli.command {
        Command::Login(args) if args.qr => login::qr(&client, &store).await,
        Command::Login(_) => login::password(&client, &store).await,
        Command::Logout => login::logout(&client, &store).await,
        Command::Connect(args) => {
            let options = connect::Options {
                keep_open: args.keep_open,
                capture: args.capture,
                status: args.status,
            };
            connect::run(&client, &store, options).await
        }
        Command::ReadState(args) => {
            let options = read_state::Options {
                channel_id: args.channel_id,
                cache: args.cache,
                watch: args.watch,
            };
            read_state::run(&client, &store, options).await
        }
        Command::Image(args) => image::run(&client, &store, args).await,
        Command::Notifications(args) => notifications::run(&client, &store, args).await,
        Command::Session(command) => messages::run(&client, &store, command).await,
    }
}

fn client(store: Arc<KeychainStore>) -> Result<DiscordClient, String> {
    let host = host::host_info()?;
    let properties = ClientProperties::desktop(&host, &ClientBuild::current(host.os));
    let client = DiscordClient::new(properties, store).map_err(|err| report(&err))?;
    // Always set, so a logout deletes them too.
    Ok(match image_directory() {
        Some(directory) => client.with_image_cache(directory),
        None => client,
    })
}

// The platform's caches directory, as the app's.
fn image_directory() -> Option<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let caches = if cfg!(target_os = "macos") {
        home?.join("Library/Caches")
    } else {
        std::env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .or_else(|| home.map(|home| home.join(".cache")))?
    };
    Some(caches.join("akari-cli").join("Images"))
}

// Colors only on a terminal, so a log redirected to a file can be grepped.
fn log_subscriber<W>(writer: W, ansi: bool, filter: EnvFilter) -> impl tracing::Subscriber
where
    W: for<'w> MakeWriter<'w> + Send + Sync + 'static,
{
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_ansi(ansi)
        .with_writer(writer)
        .finish()
}

fn report(err: &dyn Error) -> String {
    let mut text = err.to_string();
    let mut source = err.source();
    while let Some(cause) = source {
        text.push_str(": ");
        text.push_str(&cause.to_string());
        source = cause.source();
    }
    printable(&text).into_owned()
}

// Text from Discord can carry escape sequences or carriage returns that would drive the
// terminal.
fn printable(text: &str) -> Cow<'_, str> {
    let escaped = |c: char| c.is_control() && c != '\n' && c != '\t';
    if !text.chars().any(escaped) {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if escaped(c) {
            out.extend(c.escape_default());
        } else {
            out.push(c);
        }
    }
    Cow::Owned(out)
}

#[cfg(test)]
mod tests {
    use std::io;
    use std::sync::Mutex;

    use akari_core::model::UserId;
    use akari_core::properties::{Arch, ClientBuild, ClientProperties, DesktopOs, HostInfo};
    use akari_core::{DiscordClient, Endpoints, Token, TokenStore, TokenStoreError};
    use clap::CommandFactory as _;

    use super::*;
    use crate::keychain::Accounts;

    pub(crate) const ME: u64 = 100_000_000_000_000_001;

    // The keychain of a machine logged in to the READY fixture's user.
    pub(crate) struct OneAccount;

    impl TokenStore for OneAccount {
        fn load(&self, _: UserId) -> Result<Option<Token>, TokenStoreError> {
            Ok(Some(Token::new("t".to_owned())))
        }

        fn save(&self, _: UserId, _: &Token) -> Result<(), TokenStoreError> {
            Ok(())
        }

        fn delete(&self, _: UserId) -> Result<(), TokenStoreError> {
            Ok(())
        }
    }

    impl Accounts for OneAccount {
        fn current_account(&self) -> Result<Option<UserId>, TokenStoreError> {
            Ok(Some(UserId::new(ME)))
        }

        fn set_current_account(&self, _: UserId) -> Result<(), TokenStoreError> {
            Ok(())
        }

        fn clear_current_account(&self) -> Result<(), TokenStoreError> {
            Ok(())
        }
    }

    pub(crate) fn client(
        api_root: &str,
        gateway: Option<String>,
        store: Arc<dyn TokenStore>,
    ) -> DiscordClient {
        let host = HostInfo {
            os: DesktopOs::MacOs,
            os_version: "26.0.0".to_owned(),
            kernel_release: "25.0.0".to_owned(),
            arch: Arch::Arm64,
            system_locale: "en-US".to_owned(),
        };
        let properties = ClientProperties::desktop(&host, &ClientBuild::current(DesktopOs::MacOs));
        let mut endpoints = Endpoints {
            api: format!("{api_root}/api/v9/"),
            allow_plaintext: true,
            ..Endpoints::default()
        };
        if let Some(gateway) = gateway {
            endpoints.gateway = gateway;
        }
        DiscordClient::with_endpoints(properties, store, endpoints).unwrap()
    }

    fn warn() -> EnvFilter {
        EnvFilter::new("warn")
    }

    #[derive(Clone, Default)]
    struct Logs(Arc<Mutex<Vec<u8>>>);

    impl Logs {
        fn text(&self) -> String {
            String::from_utf8(self.0.lock().unwrap().clone()).unwrap()
        }
    }

    impl io::Write for Logs {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for Logs {
        type Writer = Self;

        fn make_writer(&'a self) -> Self::Writer {
            self.clone()
        }
    }

    #[test]
    fn printable_escapes_control_characters_except_newline_and_tab() {
        assert_eq!(
            printable("a\u{1b}[2Jb\rc\td\ne\u{9b}f\u{7}"),
            "a\\u{1b}[2Jb\\rc\td\ne\\u{9b}f\\u{7}"
        );
        assert!(matches!(printable("plain text"), Cow::Borrowed(_)));
    }

    #[test]
    fn errors_from_discord_are_printable() {
        let err = std::io::Error::other("Missing\u{1b}[2K Permissions");

        assert_eq!(report(&err), "Missing\\u{1b}[2K Permissions");
    }

    #[test]
    fn logs_to_a_file_carry_no_escape_sequences() {
        let plain = Logs::default();
        let colored = Logs::default();

        tracing::subscriber::with_default(log_subscriber(plain.clone(), false, warn()), || {
            tracing::warn!(event = %"MESSAGE_CREATE", "dispatch");
        });
        tracing::subscriber::with_default(log_subscriber(colored.clone(), true, warn()), || {
            tracing::warn!(event = %"MESSAGE_CREATE", "dispatch");
        });

        assert!(
            plain.text().contains("event=MESSAGE_CREATE"),
            "{}",
            plain.text()
        );
        assert!(!plain.text().contains('\u{1b}'), "{}", plain.text());
        assert!(colored.text().contains('\u{1b}'));
    }

    #[test]
    fn limits_outside_1_to_100_are_refused() {
        for limit in ["0", "101"] {
            assert!(Cli::try_parse_from(["akari-cli", "read", "1", "--limit", limit]).is_err());
        }
        assert!(Cli::try_parse_from(["akari-cli", "read", "1", "--limit", "100"]).is_ok());
    }

    #[test]
    fn repeat_nonce_is_a_hidden_send_option() {
        let cli =
            Cli::try_parse_from(["akari-cli", "send", "--repeat-nonce", "1", "hello"]).unwrap();
        let mut command = Cli::command();
        let help = command
            .find_subcommand_mut("send")
            .unwrap()
            .render_help()
            .to_string();

        let Command::Session(SessionCommand::Send {
            repeat_nonce, text, ..
        }) = cli.command
        else {
            panic!("expected send");
        };
        assert!(repeat_nonce);
        assert_eq!(text, ["hello"]);
        assert!(!help.contains("repeat"), "{help}");
    }

    #[test]
    fn flags_only_is_a_hidden_tail_option() {
        let cli = Cli::try_parse_from(["akari-cli", "tail", "--flags-only", "1"]).unwrap();
        let mut command = Cli::command();
        let help = command
            .find_subcommand_mut("tail")
            .unwrap()
            .render_help()
            .to_string();

        let Command::Session(SessionCommand::Tail {
            flags_only,
            channel_id,
        }) = cli.command
        else {
            panic!("expected tail");
        };
        assert!(flags_only);
        assert_eq!(channel_id, 1);
        assert!(!help.contains("flags"), "{help}");
    }

    #[test]
    fn notifications_take_the_focus_and_any_number_of_open_channels() {
        let parsed = |args: &[&str]| {
            let Command::Notifications(args) = Cli::try_parse_from(args).unwrap().command else {
                panic!("expected notifications");
            };
            (args.focused, args.open)
        };

        assert_eq!(parsed(&["akari-cli", "notifications"]), (false, Vec::new()));
        assert_eq!(
            parsed(&[
                "akari-cli",
                "notifications",
                "--focused",
                "--open",
                "1",
                "--open",
                "2"
            ]),
            (true, vec![1, 2])
        );
        assert!(Cli::try_parse_from(["akari-cli", "notifications", "--open", "x"]).is_err());
    }

    #[test]
    fn edits_text_may_start_with_a_hyphen() {
        let cli = Cli::try_parse_from(["akari-cli", "edit", "1", "2", "-x", "y"]).unwrap();

        assert!(matches!(
            cli.command,
            Command::Session(SessionCommand::Edit { channel_id: 1, message_id: 2, text })
                if text == ["-x", "y"]
        ));
    }

    #[test]
    fn the_reaction_commands_take_a_channel_a_message_and_an_emoji() {
        let cli = Cli::try_parse_from(["akari-cli", "react", "1", "2", "👍"]).unwrap();
        let Command::Session(SessionCommand::React {
            channel_id,
            message_id,
            emoji,
        }) = cli.command
        else {
            panic!("expected react");
        };
        assert_eq!((channel_id, message_id, emoji.as_str()), (1, 2, "👍"));

        let cli = Cli::try_parse_from(["akari-cli", "unreact", "1", "2", "wave:7"]).unwrap();
        assert!(matches!(
            cli.command,
            Command::Session(SessionCommand::Unreact { emoji, .. }) if emoji == "wave:7"
        ));
        assert!(Cli::try_parse_from(["akari-cli", "react", "1", "2"]).is_err());
    }

    #[test]
    fn edit_takes_the_new_text_and_delete_a_channel_and_a_message() {
        let cli = Cli::try_parse_from(["akari-cli", "edit", "1", "2", "-", "new", "text"]).unwrap();
        let Command::Session(SessionCommand::Edit {
            channel_id,
            message_id,
            text,
        }) = cli.command
        else {
            panic!("expected edit");
        };
        assert_eq!((channel_id, message_id), (1, 2));
        assert_eq!(text, ["-", "new", "text"]);
        assert!(Cli::try_parse_from(["akari-cli", "edit", "1", "2", ""]).is_ok());
        assert!(Cli::try_parse_from(["akari-cli", "edit", "1", "2"]).is_err());

        let cli = Cli::try_parse_from(["akari-cli", "delete", "1", "2"]).unwrap();
        assert!(matches!(
            cli.command,
            Command::Session(SessionCommand::Delete {
                channel_id: 1,
                message_id: 2
            })
        ));
        assert!(Cli::try_parse_from(["akari-cli", "delete", "1"]).is_err());
    }

    #[test]
    fn the_emoji_command_takes_a_channel_and_a_query() {
        let cli = Cli::try_parse_from(["akari-cli", "emoji", "1"]).unwrap();
        let Command::Session(SessionCommand::Emoji {
            channel_id,
            query,
            newest,
            limit,
        }) = cli.command
        else {
            panic!("expected emoji");
        };
        assert_eq!((channel_id, query, newest, limit), (1, None, None, 50));

        let cli = Cli::try_parse_from([
            "akari-cli",
            "emoji",
            "1",
            "wave",
            "--newest",
            "15.1",
            "--limit",
            "5",
        ])
        .unwrap();
        let Command::Session(SessionCommand::Emoji {
            query,
            newest,
            limit,
            ..
        }) = cli.command
        else {
            panic!("expected emoji");
        };
        assert_eq!(query.as_deref(), Some("wave"));
        assert_eq!(newest, Some(akari_core::emoji::EmojiVersion::new(15, 1)));
        assert_eq!(limit, 5);
        assert!(Cli::try_parse_from(["akari-cli", "emoji", "1", "--newest", "x"]).is_err());
        assert!(Cli::try_parse_from(["akari-cli", "emoji", "1", "--limit", "0"]).is_err());
        assert!(Cli::try_parse_from(["akari-cli", "emoji", "1", "--limit", "501"]).is_err());
        assert!(Cli::try_parse_from(["akari-cli", "emoji", "1", "--limit", "500"]).is_ok());
    }

    #[test]
    fn reactors_default_to_a_page_of_100_plain_reactions() {
        let cli = Cli::try_parse_from(["akari-cli", "reactors", "1", "2", "👍"]).unwrap();
        let Command::Session(SessionCommand::Reactors {
            burst,
            after,
            limit,
            ..
        }) = cli.command
        else {
            panic!("expected reactors");
        };
        assert_eq!((burst, after, limit), (false, None, 100));

        let cli = Cli::try_parse_from([
            "akari-cli",
            "reactors",
            "1",
            "2",
            "👍",
            "--burst",
            "--after",
            "9",
            "--limit",
            "3",
        ])
        .unwrap();
        assert!(matches!(
            cli.command,
            Command::Session(SessionCommand::Reactors {
                burst: true,
                after: Some(9),
                limit: 3,
                ..
            })
        ));
        for limit in ["0", "101"] {
            let args = ["akari-cli", "reactors", "1", "2", "👍", "--limit", limit];
            assert!(Cli::try_parse_from(args).is_err());
        }
    }

    #[test]
    fn send_joins_the_words_of_its_text() {
        let cli = Cli::try_parse_from(["akari-cli", "send", "1", "hello", "there"]).unwrap();

        let Command::Session(SessionCommand::Send { text, .. }) = cli.command else {
            panic!("expected send");
        };
        assert_eq!(text.join(" "), "hello there");
    }

    #[test]
    fn send_takes_the_message_it_answers_and_whether_to_ping() {
        let reply = |args: &[&str]| {
            let cli = Cli::try_parse_from(args).unwrap();
            let Command::Session(SessionCommand::Send {
                reply,
                no_mention,
                channel_id,
                text,
                ..
            }) = cli.command
            else {
                panic!("expected send");
            };
            (reply, no_mention, channel_id, text.join(" "))
        };

        assert_eq!(
            reply(&["akari-cli", "send", "--reply", "7", "1", "hi", "there"]),
            (Some(7), false, 1, "hi there".to_owned())
        );
        assert_eq!(
            reply(&[
                "akari-cli",
                "send",
                "--reply",
                "7",
                "--no-mention",
                "1",
                "hi"
            ]),
            (Some(7), true, 1, "hi".to_owned())
        );
        assert_eq!(
            reply(&["akari-cli", "send", "1", "about", "--reply", "7"]),
            (None, false, 1, "about --reply 7".to_owned())
        );
        assert!(Cli::try_parse_from(["akari-cli", "send", "--no-mention", "1", "hi"]).is_err());
        assert!(
            Cli::try_parse_from([
                "akari-cli",
                "send",
                "--reply",
                "7",
                "--repeat-nonce",
                "1",
                "hi"
            ])
            .is_err()
        );
    }
}
