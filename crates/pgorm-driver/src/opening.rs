//! A transaction's `START TRANSACTION`, deferred until its first request.
//!
//! A deferred transaction sends nothing as it opens. The first request of the
//! extended protocol made on its client carries the `START TRANSACTION` ahead
//! of its own messages and inside its own `Sync`, as `Parse`, `Bind` and
//! `Execute` of the unnamed statement and portal: the server skips the rest
//! of a `Sync` group after an error, so a refused `START TRANSACTION` skips
//! the request, which never runs outside the transaction and answers with the
//! refusal. Any other request first sends the `START TRANSACTION` alone and
//! awaits it. Until a request learns the outcome, the next one asks with a
//! lone `Sync`, whose `ReadyForQuery` says whether a transaction is open.
//!
//! The state lives beside the client rather than in the transaction, since
//! what a transaction runs reaches the client by several routes, a statement
//! cache's preparing among them. A `Parse` and a statement's `Close` are not
//! part of a transaction, so they neither carry nor wait for the opening.

use crate::client::{InnerClient, Responses};
use crate::codec::FrontendMessage;
use crate::connection::RequestMessages;
use crate::error::DbError;
use crate::{Error, query};
use bytes::{Bytes, BytesMut};
use log::debug;
use parking_lot::Mutex;
use pgorm_protocol::message::backend::Message;
use pgorm_protocol::message::frontend;
use std::sync::Arc;

/// Where a client's deferred `START TRANSACTION` stands.
#[derive(Debug, Default)]
pub(crate) enum Opening {
    /// Nothing is deferred: requests go as they are.
    #[default]
    Settled,
    /// Not yet sent: the next request carries it, or sends it alone first.
    Pending(String),
    /// Sent, its outcome not yet read.
    Unanswered,
    /// The server refused it, so no transaction is open and every request
    /// made in it is refused with its error, unsent. `None` is an outcome a
    /// lone `Sync` learned, the refusal itself never read.
    Refused(Option<Box<DbError>>),
}

/// The state, shared by the client and the answer of the request that
/// carried the `START TRANSACTION`.
pub(crate) type Slot = Arc<Mutex<Opening>>;

/// How a deferred transaction's opening ended, once no answer is awaited.
pub(crate) enum Outcome {
    /// The `START TRANSACTION` was sent and taken: a transaction is open.
    Opened,
    /// Nothing was sent.
    Unsent,
    /// The server refused it with this, which ends the transaction unopened.
    Refused(Error),
}

/// The answers to a carried `START TRANSACTION` that come ahead of its
/// carrier's own, read off and recorded in the slot.
pub(crate) struct Carried {
    slot: Slot,
}

impl Carried {
    /// Read `message`, one of the carried opening's answers: whether it is
    /// the last of them.
    pub(crate) fn read(&self, message: &Message) -> Result<bool, Error> {
        match message {
            Message::ParseComplete | Message::BindComplete => Ok(false),
            Message::CommandComplete(_) => {
                let mut opening = self.slot.lock();
                if matches!(*opening, Opening::Unanswered) {
                    *opening = Opening::Settled;
                }
                Ok(true)
            }
            _ => Err(Error::unexpected_message()),
        }
    }

    /// Record the server's refusal of the carried opening.
    pub(crate) fn refused(&self, refusal: &Error) {
        let mut opening = self.slot.lock();
        if matches!(*opening, Opening::Unanswered) {
            *opening = Opening::Refused(refusal.as_db_error().cloned().map(Box::new));
        }
    }
}

impl InnerClient {
    /// Defer `statement`, a `START TRANSACTION`, to the next request.
    pub(crate) fn defer_opening(&self, statement: String) {
        *self.opening.lock() = Opening::Pending(statement);
    }

    /// Give up whatever is deferred, the transaction having ended.
    pub(crate) fn settle_opening(&self) {
        *self.opening.lock() = Opening::Settled;
    }

    /// Send `request`, a request of the extended protocol that ends in its
    /// own `Sync`, carrying a pending `START TRANSACTION` ahead of it.
    pub(crate) async fn send_statement(&self, request: Bytes) -> Result<Responses, Error> {
        loop {
            {
                let mut opening = self.opening.lock();
                match &*opening {
                    Opening::Settled => {
                        return self.send(RequestMessages::Single(FrontendMessage::Raw(request)));
                    }
                    Opening::Pending(statement) => {
                        debug!("carrying deferred statement: {statement}");
                        let carrier = self.with_buf(|buf| {
                            encode_opening(statement, buf)?;
                            buf.extend_from_slice(&request);
                            Ok::<_, Error>(buf.split().freeze())
                        })?;
                        *opening = Opening::Unanswered;
                        let mut responses =
                            self.send(RequestMessages::Single(FrontendMessage::Raw(carrier)))?;
                        responses.carry(Carried {
                            slot: self.opening.clone(),
                        });
                        return Ok(responses);
                    }
                    Opening::Refused(refused) => {
                        return Err(Error::unopened(refused.as_deref().cloned()));
                    }
                    Opening::Unanswered => {}
                }
            }
            self.ask_opening().await?;
        }
    }

    /// Make sure a pending `START TRANSACTION` has gone out and been taken
    /// before a request that cannot carry it, a simple query or a COPY,
    /// sending it alone if it is pending.
    pub(crate) async fn open_alone(&self) -> Result<(), Error> {
        loop {
            let sent = {
                let mut opening = self.opening.lock();
                match &*opening {
                    Opening::Settled => return Ok(()),
                    Opening::Refused(refused) => {
                        return Err(Error::unopened(refused.as_deref().cloned()));
                    }
                    Opening::Unanswered => None,
                    Opening::Pending(statement) => {
                        debug!("executing statement batch: {statement}");
                        let request = self.with_buf(|buf| {
                            frontend::query(statement, buf).map_err(Error::encode)?;
                            Ok::<_, Error>(buf.split().freeze())
                        })?;
                        *opening = Opening::Unanswered;
                        Some(self.send(RequestMessages::Single(FrontendMessage::Raw(request)))?)
                    }
                }
            };
            match sent {
                None => self.ask_opening().await?,
                Some(mut responses) => {
                    let outcome = drained(&mut responses).await;
                    let mut opening = self.opening.lock();
                    if matches!(*opening, Opening::Unanswered) {
                        *opening = match &outcome {
                            Ok(()) => Opening::Settled,
                            Err(error) => {
                                Opening::Refused(error.as_db_error().cloned().map(Box::new))
                            }
                        };
                    }
                    return outcome;
                }
            }
        }
    }

    /// How the deferred opening ended, asking first if its outcome is still
    /// to be read.
    pub(crate) async fn opening_outcome(&self) -> Result<Outcome, Error> {
        loop {
            {
                let opening = self.opening.lock();
                match &*opening {
                    Opening::Settled => return Ok(Outcome::Opened),
                    Opening::Pending(_) => return Ok(Outcome::Unsent),
                    Opening::Refused(refused) => {
                        return Ok(Outcome::Refused(Error::unopened(
                            refused.as_deref().cloned(),
                        )));
                    }
                    Opening::Unanswered => {}
                }
            }
            self.ask_opening().await?;
        }
    }

    /// Whether a transaction's end, dropped unawaited, has a `ROLLBACK` to
    /// queue: not when its `START TRANSACTION` was never sent or was refused.
    /// The deferred opening is given up either way.
    pub(crate) fn opening_was_sent(&self) -> bool {
        let mut opening = self.opening.lock();
        let sent = matches!(*opening, Opening::Settled | Opening::Unanswered);
        *opening = Opening::Settled;
        sent
    }

    /// Learn whether an unanswered `START TRANSACTION` was taken, from the
    /// `ReadyForQuery` a lone `Sync` sent after it is answered with.
    async fn ask_opening(&self) -> Result<(), Error> {
        let status = query::transaction_status(self).await?;
        let mut opening = self.opening.lock();
        if matches!(*opening, Opening::Unanswered) {
            *opening = match status {
                b'I' => Opening::Refused(None),
                _ => Opening::Settled,
            };
        }
        Ok(())
    }
}

/// `statement` as `Parse`, `Bind` and `Execute` of the unnamed statement and
/// portal, with no `Sync` of its own.
fn encode_opening(statement: &str, buf: &mut BytesMut) -> Result<(), Error> {
    frontend::parse("", statement, std::iter::empty(), buf).map_err(Error::encode)?;
    frontend::bind(
        "",
        "",
        std::iter::empty::<i16>(),
        std::iter::empty::<()>(),
        |(), _| Ok(pgorm_protocol::IsNull::No),
        std::iter::empty::<i16>(),
        buf,
    )
    .map_err(|error| match error {
        frontend::BindError::Conversion(error) => Error::encode(std::io::Error::other(error)),
        frontend::BindError::Serialization(error) => Error::encode(error),
    })?;
    frontend::execute("", 0, buf).map_err(Error::encode)
}

/// Read a simple query's answers to its `ReadyForQuery`.
async fn drained(responses: &mut Responses) -> Result<(), Error> {
    loop {
        match responses.next().await? {
            Message::ReadyForQuery(_) => return Ok(()),
            Message::CommandComplete(_)
            | Message::EmptyQueryResponse
            | Message::RowDescription(_)
            | Message::DataRow(_) => {}
            _ => return Err(Error::unexpected_message()),
        }
    }
}
