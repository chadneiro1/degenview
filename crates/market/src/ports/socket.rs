//! How a venue asks a question of a service that has no HTTP address: one message over a
//! WebSocket, one message back. The app's side (`service::wiring`) owns the connection, the proxy,
//! the deadlines and the pacing; a venue only words the question and reads the answer. A feed that
//! listens is not this: see `venue::socket`.

use super::http::{Error, Pace};
use std::time::Duration;

/// One question and where it is asked.
#[derive(Clone, Copy, Debug)]
pub struct Question<'a> {
    pub url: &'a str,
    pub host: &'a str,
    pub port: u16,
    pub message: &'a str,
    /// The host's schedule the question waits its turn on, before it is sent.
    pub pace: Option<Pace>,
}

/// What a message heard in a [`Conversation`] means to the step waiting on it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Heard {
    /// Not what the step waits for: read on.
    Waiting,
    /// What the step waited for: the next step speaks, and after the last the conversation ends.
    Next,
    /// The service refused: the conversation ends here, with what was heard.
    Stop,
}

/// One turn of a conversation: a message sent (none for a step that only listens, such as to a
/// greeting the service sends on its own), then messages read until `until` says what it waited
/// for came.
#[derive(Clone, Copy)]
pub struct Step<'a> {
    pub send: Option<&'a str>,
    pub until: &'a (dyn Fn(&str) -> Heard + Sync),
}

/// Several turns on one connection, for a service whose answer takes more than one message or
/// comes after a sign-in (Tradovate's history: a greeting, then a sign-in, then the bars, a page
/// at a time).
#[derive(Clone, Copy)]
pub struct Conversation<'a> {
    pub url: &'a str,
    pub host: &'a str,
    pub port: u16,
    pub steps: &'a [Step<'a>],
    /// A message the service wants every so often from a client that is only listening, and how
    /// often; `None` where it wants none.
    pub beat: Option<(&'a str, Duration)>,
    /// The host's schedule the conversation waits its turn on, before it connects.
    pub pace: Option<Pace>,
}

pub trait Socket: Send + Sync {
    /// Sends the message and returns the first message answered. A connection carries one question
    /// at a time, so that is its answer.
    fn ask(&self, question: &Question<'_>) -> Result<String, Error>;

    /// Holds the conversation on a connection of its own, and returns every text message heard, in
    /// order, up to the one that ended it. A step whose message does not come in time fails it.
    fn converse(&self, conversation: &Conversation<'_>) -> Result<Vec<String>, Error>;
}
