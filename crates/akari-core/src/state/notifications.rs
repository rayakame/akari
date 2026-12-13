/// Which of the official client's body rules a notification follows, in its order (module
/// 411238); the host words it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum NotificationBody {
    /// "Forwarded a message".
    Forwarded,
    /// "Sent a sticker: {name}", for the message's first sticker.
    Sticker { name: Box<str> },
    /// "[poll] {question}".
    Poll { question: Box<str> },
    /// "The poll {question} has closed": a poll's result, its question from the result's embed.
    PollResult { question: Box<str> },
    /// A system message: its line as the message list words it.
    System,
    /// The message's content, which isn't empty, as the notification rules parse it.
    Content,
    /// The first embed's text, without content: its title and description, else its first field.
    Embed { text: Box<str> },
    /// "Sent a voice message".
    VoiceMessage,
    /// "Uploaded {file_name}", for the first attachment: its title with the file's extension.
    Upload { file_name: Box<str> },
    /// Nothing to say: the notification has no body.
    Empty,
}
