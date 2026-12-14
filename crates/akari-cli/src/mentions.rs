use std::process::ExitCode;

use akari_core::model::{ChannelId, ChannelType, GuildId, MessageId, Snowflake};
use akari_core::state::{Channel, MentionsFilter, Store};
use akari_core::{Account, RequestError};
use clap::Subcommand;

use crate::report;

const PAGE: usize = 25;

/// The inbox's recent mentions.
#[derive(Subcommand)]
pub enum MentionsCommand {
    /// List a page of your recent mentions, the newest first: each message's ID, its channel's
    /// and where the channel is (its server, a DM, a message request or spam). IDs and counts
    /// only.
    List {
        /// Leave out @everyone and @here.
        #[arg(long)]
        no_everyone: bool,
        /// Leave out mentions of your roles.
        #[arg(long)]
        no_roles: bool,
        /// Only this server's mentions.
        #[arg(long, value_name = "GUILD_ID")]
        guild: Option<u64>,
        /// The page before this message; the newer pages are asked for first, as the inbox
        /// pages.
        #[arg(long, value_name = "MESSAGE_ID")]
        before: Option<u64>,
    },
    /// Take a mention off the list, as the inbox's check mark does.
    Remove { message_id: u64 },
}

pub async fn run(account: &Account, command: MentionsCommand) -> ExitCode {
    let done = match command {
        MentionsCommand::List {
            no_everyone,
            no_roles,
            guild,
            before,
        } => {
            let filter = MentionsFilter::new(!no_everyone, !no_roles, guild.map(GuildId::new));
            lines(account, filter, before.map(MessageId::new)).await
        }
        MentionsCommand::Remove { message_id } => account
            .remove_mention(Snowflake::new(message_id))
            .await
            .map(|()| vec!["Removed.".to_owned()])
            .map_err(|err| format!("Couldn't remove the mention: {}", report(&err))),
    };
    match done {
        Ok(lines) => {
            for line in lines {
                println!("{line}");
            }
            ExitCode::SUCCESS
        }
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}

pub(crate) async fn lines(
    account: &Account,
    filter: MentionsFilter,
    before: Option<MessageId>,
) -> Result<Vec<String>, String> {
    let failed = |err: RequestError| format!("Couldn't load the mentions: {}", report(&err));
    let store = account.store();
    // Open, the list keeps every page the walk to `before` asks for.
    account.set_inbox_open(true);
    account.set_mentions_filter(filter);
    account.load_mentions().await.map_err(failed)?;
    if let Some(before) = before {
        while store.mentions().has_more && !reached(store, before) {
            account.load_more_mentions().await.map_err(failed)?;
        }
    }
    let page = store.mentions();
    let shown: Vec<_> = page
        .items
        .iter()
        .filter(|row| before.is_none_or(|before| row.id < before))
        .collect();
    let mut lines: Vec<String> = shown
        .iter()
        .take(PAGE)
        .map(|row| {
            let channel = store.channel(row.channel_id);
            row_line(row.id, row.channel_id, &place(channel.as_deref()))
        })
        .collect();
    let more = page.has_more || shown.len() > PAGE;
    lines.push(summary(shown.len().min(PAGE), more));
    Ok(lines)
}

fn reached(store: &Store, before: MessageId) -> bool {
    store
        .mentions()
        .items
        .iter()
        .filter(|row| row.id < before)
        .count()
        >= PAGE
}

// The store lists rows of channels it has; one can go between two reads.
fn place(channel: Option<&Channel>) -> String {
    let Some(channel) = channel else {
        return "unknown channel".to_owned();
    };
    match (channel.kind, channel.guild_id) {
        (ChannelType::Dm | ChannelType::GroupDm, _) => {
            private_place(channel.kind, channel.message_request, channel.spam).to_owned()
        }
        (_, guild) => {
            let kind = if channel.thread.is_some() {
                "thread"
            } else {
                "channel"
            };
            let guild = guild.map_or(0, GuildId::get);
            format!("{kind} in {guild}")
        }
    }
}

fn private_place(kind: ChannelType, request: bool, spam: bool) -> &'static str {
    match (spam, request, kind) {
        (true, _, _) => "spam",
        (_, true, _) => "message request",
        (_, _, ChannelType::GroupDm) => "group DM",
        _ => "DM",
    }
}

fn row_line(message: MessageId, channel: ChannelId, place: &str) -> String {
    format!("{}  {}  {place}", message.get(), channel.get())
}

fn summary(count: usize, more: bool) -> String {
    let noun = if count == 1 { "mention" } else { "mentions" };
    format!("{count} {noun}, more: {}", if more { "yes" } else { "no" })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_names_its_message_its_channel_and_where_that_is() {
        assert_eq!(
            row_line(MessageId::new(7), ChannelId::new(5), "thread in 3"),
            "7  5  thread in 3"
        );
    }

    #[test]
    fn a_channel_gone_between_two_reads_says_so() {
        assert_eq!(place(None), "unknown channel");
    }

    #[test]
    fn a_private_channel_says_whether_it_is_a_request_or_spam() {
        assert_eq!(private_place(ChannelType::Dm, false, false), "DM");
        assert_eq!(
            private_place(ChannelType::GroupDm, false, false),
            "group DM"
        );
        assert_eq!(
            private_place(ChannelType::Dm, true, false),
            "message request"
        );
        assert_eq!(
            private_place(ChannelType::GroupDm, true, false),
            "message request"
        );
        assert_eq!(private_place(ChannelType::Dm, true, true), "spam");
    }

    #[test]
    fn the_summary_counts_and_says_whether_more_come() {
        assert_eq!(summary(1, false), "1 mention, more: no");
        assert_eq!(summary(25, true), "25 mentions, more: yes");
    }
}
