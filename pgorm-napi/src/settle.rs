//! How an operation's outcome crosses from the runtime back to JavaScript.

use crate::errors::FailureJs as _;
use std::{fmt, future::Future, panic::AssertUnwindSafe};

use futures_util::FutureExt as _;
use neon::{event::Channel, prelude::*, types::Deferred};
use pgorm_bindings::transaction::Reply;

use crate::{errors::Failure, runtime::runtime};

/// Start `work` on the runtime and return the promise its outcome settles,
/// `resolve` turning a success into the value the promise resolves with.
///
/// Work that panics rejects with an `InternalError`, so no promise is left
/// pending by a failure on the runtime: the panic is caught around the work
/// alone, so the task still holds the [`Settle`] and settles it. Nothing of
/// the caller's is held across the unwind but what the work owns, which the
/// unwind drops, so asserting it unwind-safe observes no broken invariant.
// [spec:pgorm:req:napi.promises]
pub(crate) fn promise<'cx, T, W, R>(
    cx: &mut FunctionContext<'cx>,
    work: W,
    resolve: R,
) -> JsResult<'cx, JsPromise>
where
    T: Send + 'static,
    W: Future<Output = Result<T, Failure>> + Send + 'static,
    R: for<'a> FnOnce(&mut Cx<'a>, T) -> JsResult<'a, JsValue> + Send + 'static,
{
    let runtime = runtime(cx)?;
    let (settle, promise) = Settle::new(cx)?;
    runtime.spawn(async move {
        let outcome = AssertUnwindSafe(work)
            .catch_unwind()
            .await
            .unwrap_or_else(|payload| Err(pgorm_bindings::panicked(payload.as_ref())));
        settle.with(outcome, resolve);
    });
    Ok(promise)
}

/// A promise, settled from the runtime with an operation's outcome.
///
/// It is settled by a closure sent through the instance's shared channel, so
/// on the JavaScript thread of the instance that started the work. It holds a
/// reference to that channel, which keeps the thread's event loop alive while
/// the work is in flight, and the settling closure releases it as it runs.
/// Dropped on the runtime instead, a referenced channel has Neon send a second
/// closure across to release it.
// [spec:pgorm:req:napi.promises]
pub(crate) struct Settle {
    deferred: Deferred,
    channel: Channel,
    held: Held,
}

/// The referenced channel a settling closure releases. Neon drops a closure
/// it could not deliver, its instance torn down, while holding the lock a
/// channel's own release takes, so a channel dropped there would wait on
/// itself forever: it is handed to the runtime to drop.
// [spec:pgorm:req:napi.exit]
struct Held {
    channel: Option<Channel>,
    runtime: tokio::runtime::Handle,
}

impl Drop for Held {
    fn drop(&mut self) {
        if let Some(channel) = self.channel.take() {
            self.runtime.spawn(async move { drop(channel) });
        }
    }
}

impl fmt::Debug for Settle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Settle").finish_non_exhaustive()
    }
}

impl Settle {
    /// A promise and what settles it.
    pub(crate) fn new<'cx>(
        cx: &mut impl Context<'cx>,
    ) -> NeonResult<(Self, Handle<'cx, JsPromise>)> {
        let runtime = runtime(cx)?.handle().clone();
        let held = cx.channel();
        let mut channel = held.clone();
        channel.unref(cx);
        let (deferred, promise) = cx.promise();
        Ok((
            Self {
                deferred,
                channel,
                held: Held {
                    channel: Some(held),
                    runtime,
                },
            },
            promise,
        ))
    }

    /// Settle the promise with `outcome`, `resolve` turning a success into
    /// the value it resolves with. A send fails only once the instance is
    /// being torn down — the process exiting or its worker terminated — when
    /// no JavaScript is left to settle the promise for, and the outcome is
    /// dropped.
    // [spec:pgorm:req:napi.exit]
    pub(crate) fn with<T, R>(self, outcome: Result<T, Failure>, resolve: R)
    where
        T: Send + 'static,
        R: for<'a> FnOnce(&mut Cx<'a>, T) -> JsResult<'a, JsValue> + Send + 'static,
    {
        let Self {
            deferred,
            channel,
            mut held,
        } = self;
        let _ = deferred.try_settle_with(&channel, move |mut cx| {
            if let Some(mut held) = held.channel.take() {
                held.unref(&mut cx);
            }
            match outcome {
                Ok(value) => resolve(&mut cx, value),
                Err(failure) => {
                    let error = failure.into_js(&mut cx)?;
                    cx.throw(error)
                }
            }
        });
    }
}

/// A promise a transaction's frame settles itself, from its own task on the
/// runtime, with the outcome of the request `send` hands it the reply for.
// [spec:pgorm:req:napi.promises]
pub(crate) fn replied<'cx, T, R>(
    cx: &mut FunctionContext<'cx>,
    send: impl FnOnce(Reply<T>),
    resolve: R,
) -> JsResult<'cx, JsPromise>
where
    T: Send + 'static,
    R: for<'a> FnOnce(&mut Cx<'a>, T) -> JsResult<'a, JsValue> + Send + 'static,
{
    let (settle, promise) = Settle::new(cx)?;
    send(Reply::new(move |outcome| {
        settle.with(outcome, resolve);
        true
    }));
    Ok(promise)
}

/// A promise already rejected with `failure`, for an operation refused
/// before any work could start.
pub(crate) fn rejected<'cx>(
    cx: &mut FunctionContext<'cx>,
    failure: Failure,
) -> JsResult<'cx, JsPromise> {
    let (deferred, promise) = cx.promise();
    let error = failure.into_js(cx)?;
    deferred.reject(cx, error);
    Ok(promise)
}
