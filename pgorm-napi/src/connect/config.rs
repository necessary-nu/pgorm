//! A pool's configuration, read from the connection string and the options
//! JavaScript passes into pgorm-bindings' settings, which decide them the
//! same way for both bindings.

use std::{collections::BTreeMap, num::NonZeroUsize, time::Duration};

use neon::prelude::*;
use pgorm::{
    Config, ManagerConfig, NoTls, PoolBuilder, RecyclingMethod, Runtime, StatementCacheSize,
};
use pgorm_bindings::{
    Built, Connector, Dialect, HookEvent, PoolOptions, PoolSettings, Redactions, TlsMode,
    TlsSettings, classify,
};

use super::hooks::{self, Callable};
use crate::{
    errors::Failure,
    statements::pick,
    values::read::{refuse, string, text},
};

pub(crate) const DIALECT: Dialect = Dialect::JavaScript;

/// Startup session option matching `pgorm::connect_read_only`, appended after
/// any caller-supplied `options` so `DISCARD ALL` / `RESET ALL` return to `on`.
const READ_ONLY_OPTION: &str = "-c default_transaction_read_only=on";

/// What the options every pool built from one connection string shares say.
#[derive(Debug)]
pub(crate) struct Shared {
    dsn: String,
    tls: TlsSettings,
    connect_timeout: Option<Duration>,
    recycling_method: Option<pgorm::RecyclingMethod>,
    statement_cache_size: usize,
    statement_cache_channel: Option<String>,
}

/// What one pool's own options say: Rust's `PoolBuilder` closure's, how
/// long acquiring waits, and the functions its hooks call.
pub(crate) type Shape = PoolOptions<Callable>;

pub(super) fn option<'cx>(
    cx: &mut Cx<'cx>,
    options: Handle<'cx, JsObject>,
    name: &str,
) -> NeonResult<Option<Handle<'cx, JsValue>>> {
    let value: Handle<JsValue> = options.get(cx, name)?;
    Ok(if value.is_a::<JsUndefined, _>(cx) {
        None
    } else {
        Some(value)
    })
}

/// A count option: a non-negative safe integer.
fn count<'cx>(
    cx: &mut Cx<'cx>,
    options: Handle<'cx, JsObject>,
    name: &str,
    default: usize,
) -> NeonResult<usize> {
    let Some(value) = option(cx, options, name)? else {
        return Ok(default);
    };
    let number = match value.downcast::<JsNumber, _>(cx) {
        Ok(number) => number.value(cx),
        Err(_) => return cx.throw_type_error(format!("{name} is a number")),
    };
    if number.fract() != 0.0 || !(0.0..=9_007_199_254_740_991.0).contains(&number) {
        return refuse(cx, format!("{name} is a non-negative integer"));
    }
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    Ok(number as usize)
}

/// A duration option, in milliseconds: positive and finite.
fn milliseconds<'cx>(
    cx: &mut Cx<'cx>,
    options: Handle<'cx, JsObject>,
    name: &str,
) -> NeonResult<Option<Duration>> {
    let Some(value) = option(cx, options, name)? else {
        return Ok(None);
    };
    let number = match value.downcast::<JsNumber, _>(cx) {
        Ok(number) => number.value(cx),
        Err(_) => return cx.throw_type_error(format!("{name} is a number of milliseconds")),
    };
    match Duration::try_from_secs_f64(number / 1000.0) {
        Ok(duration) if number > 0.0 => Ok(Some(duration)),
        _ => refuse(
            cx,
            format!("{name} is a positive, finite number of milliseconds"),
        ),
    }
}

/// PEM text, as a string or a `Uint8Array`.
fn pem<'cx>(
    cx: &mut Cx<'cx>,
    options: Handle<'cx, JsObject>,
    name: &str,
) -> NeonResult<Option<Vec<u8>>> {
    match option(cx, options, name)? {
        None => Ok(None),
        Some(value) if value.is_a::<JsString, _>(cx) => Ok(Some(string(cx, value)?.into_bytes())),
        Some(value) => match value.downcast::<JsUint8Array, _>(cx) {
            Ok(bytes) => {
                use neon::types::buffer::TypedArray;
                Ok(Some(bytes.as_slice(cx).to_vec()))
            }
            Err(_) => {
                cx.throw_type_error(format!("{name} is PEM text, as a string or a Uint8Array"))
            }
        },
    }
}

/// A hook option: a function, which `lib/connections.js` has wrapped.
fn callable<'cx>(
    cx: &mut Cx<'cx>,
    options: Handle<'cx, JsObject>,
    name: &str,
) -> NeonResult<Option<Callable>> {
    match option(cx, options, name)? {
        None => Ok(None),
        Some(value) => match value.downcast::<JsFunction, _>(cx) {
            Ok(function) => Ok(Some(Callable::new(cx, function))),
            Err(_) => cx.throw_type_error(format!("{name} is a function")),
        },
    }
}

/// The `recycle` and `recycleSql` options: one of the named methods, SQL of
/// the program's own, or neither, which pgorm-bindings decides.
fn recycling<'cx>(
    cx: &mut Cx<'cx>,
    options: Handle<'cx, JsObject>,
) -> NeonResult<Option<pgorm::RecyclingMethod>> {
    let recycle = match option(cx, options, "recycle")? {
        Some(recycle) => Some(pick(
            cx,
            recycle,
            "recycle",
            &[
                ("verified", pgorm::RecyclingMethod::Verified),
                ("fast", pgorm::RecyclingMethod::Fast),
                ("clean", pgorm::RecyclingMethod::Clean),
            ],
        )?),
        None => None,
    };
    let recycle_sql = match option(cx, options, "recycleSql")? {
        Some(sql) => Some(text(cx, sql, "recycleSql")?),
        None => None,
    };
    Ok(match (recycle, recycle_sql) {
        (Some(_), Some(_)) => {
            return cx.throw_type_error("recycle and recycleSql both say how to recycle: give one");
        }
        (_, Some(sql)) => Some(pgorm::RecyclingMethod::Custom(sql)),
        (method, None) => method,
    })
}

impl Shared {
    /// `dsn` and the shared options, as JavaScript passes them.
    // [spec:pgorm:req:bindings.connections+5]
    // [spec:pgorm:req:bindings.tls+1]
    // [spec:pgorm:req:napi.lifecycle+3]
    pub(crate) fn read<'cx>(
        cx: &mut Cx<'cx>,
        dsn: Handle<'cx, JsValue>,
        options: Handle<'cx, JsObject>,
    ) -> NeonResult<Self> {
        let dsn = text(cx, dsn, "a connection string")?;
        let tls = match option(cx, options, "tls")? {
            Some(tls) => Some(pick(cx, tls, "tls", &TlsMode::NAMES)?),
            None => None,
        };
        let tls = TlsSettings {
            mode: tls,
            ca: pem(cx, options, "ca")?,
            cert: pem(cx, options, "cert")?,
            key: pem(cx, options, "key")?,
        };
        let recycling_method = recycling(cx, options)?;
        let statement_cache_channel = match option(cx, options, "statementCacheChannel")? {
            Some(channel) => Some(text(cx, channel, "statementCacheChannel")?),
            None => None,
        };
        Ok(Self {
            dsn,
            tls,
            connect_timeout: milliseconds(cx, options, "connectTimeout")?,
            recycling_method,
            statement_cache_size: count(cx, options, "statementCacheSize", 128)?,
            statement_cache_channel,
        })
    }

    fn settings(self, tag: Option<String>) -> PoolSettings {
        PoolSettings {
            dsn: self.dsn,
            tls: self.tls,
            connect_timeout: self.connect_timeout,
            recycling_method: self.recycling_method,
            statement_cache_size: self.statement_cache_size,
            statement_cache_channel: self.statement_cache_channel,
            tag,
        }
    }

    /// A pool shaped as `shape` says, tagged `tag`. TLS verifies the server's
    /// certificate and host name unless the connection string says
    /// `sslmode=disable` or the `tls` option names a weaker mode; there is no
    /// silent fallback to plaintext.
    // [spec:pgorm:req:bindings.connections+5]
    pub(crate) fn build(self, tag: Option<String>, shape: Shape) -> Result<Built, Failure> {
        self.settings(tag).pool(
            &shape,
            |event, callable, secrets| hooks::hook(event, callable.clone(), secrets.clone()),
            DIALECT,
        )
    }

    /// A read-only pool shaped as `shape` says, tagged `tag`: on PostgreSQL
    /// every session starts with `-c default_transaction_read_only=on` appended
    /// after any caller options; on native Turso an existing file opens
    /// read-only and `:memory:` is refused before opening anything.
    pub(crate) fn build_read_only(
        self,
        tag: Option<String>,
        shape: Shape,
    ) -> Result<Built, Failure> {
        build_read_only_pool(self, tag, &shape, |event, callable, secrets| {
            hooks::hook(event, callable.clone(), secrets.clone())
        })
    }

    /// One pool per entry of `shapes`, each tagged with its key, in the
    /// tags' order.
    // [spec:pgorm:req:bindings.multi-pool]
    pub(crate) fn build_multi(
        self,
        shapes: BTreeMap<String, Shape>,
    ) -> Result<Vec<(String, Built)>, Failure> {
        self.settings(None).pools(
            &shapes,
            |event, callable, secrets| hooks::hook(event, callable.clone(), secrets.clone()),
            DIALECT,
        )
    }

    /// The connection string and TLS options, for a listener of their own.
    pub(crate) fn listener_parts(&self) -> (&str, &TlsSettings, Duration) {
        (
            &self.dsn,
            &self.tls,
            self.connect_timeout.unwrap_or(Duration::from_secs(10)),
        )
    }
}

/// One pool's own options, as JavaScript passes them.
// [spec:pgorm:req:bindings.connections+5]
// [spec:pgorm:req:bindings.pool-hooks]
pub(crate) fn shape<'cx>(cx: &mut Cx<'cx>, options: Handle<'cx, JsObject>) -> NeonResult<Shape> {
    let queue_mode = match option(cx, options, "queueMode")? {
        Some(mode) => pick(
            cx,
            mode,
            "queueMode",
            &[
                ("fifo", pgorm::QueueMode::Fifo),
                ("lifo", pgorm::QueueMode::Lifo),
            ],
        )?,
        None => pgorm::QueueMode::Fifo,
    };
    Ok(Shape {
        max_size: count(cx, options, "maxSize", 10)?,
        acquire_timeout: milliseconds(cx, options, "acquireTimeout")?
            .unwrap_or(Duration::from_secs(30)),
        wait_timeout: milliseconds(cx, options, "waitTimeout")?,
        create_timeout: milliseconds(cx, options, "createTimeout")?,
        recycle_timeout: milliseconds(cx, options, "recycleTimeout")?,
        queue_mode,
        post_create: callable(cx, options, "postCreate")?,
        pre_recycle: callable(cx, options, "preRecycle")?,
        post_recycle: callable(cx, options, "postRecycle")?,
    })
}

/// Build a read-only pool with the same option validation as `PoolSettings::pool`,
/// configuring PostgreSQL startup options or native Turso read-only mode.
fn build_read_only_pool<C>(
    shared: Shared,
    tag: Option<String>,
    options: &PoolOptions<C>,
    hook: impl Fn(HookEvent, &C, &Redactions) -> pgorm::Hook,
) -> Result<Built, Failure> {
    if options.max_size == 0 || options.max_size > tokio::sync::Semaphore::MAX_PERMITS {
        return Err(Failure::Construction(format!(
            "{} is outside the supported range",
            DIALECT.option("max_size")
        )));
    }
    let mut config: Config = shared
        .dsn
        .parse()
        .map_err(|_| Failure::Construction("invalid PostgreSQL connection string".to_owned()))?;
    if !config.is_turso() && config.get_hosts().is_empty() {
        return Err(Failure::Construction(
            "the connection string names no host".to_owned(),
        ));
    }
    if !config.is_turso() {
        config.connect_timeout(shared.connect_timeout.unwrap_or(Duration::from_secs(10)));
    }
    if shared
        .statement_cache_channel
        .as_ref()
        .is_some_and(|channel| channel.is_empty() || channel.len() > 63)
    {
        return Err(Failure::Construction(format!(
            "{} must be a channel name of 1 to 63 bytes",
            DIALECT.option("statement_cache_channel")
        )));
    }
    if tag.as_ref().is_some_and(String::is_empty) {
        return Err(Failure::Construction(format!(
            "{} must not be empty",
            DIALECT.option("tag")
        )));
    }
    let manager = ManagerConfig {
        recycling_method: shared.recycling_method.unwrap_or(RecyclingMethod::Fast),
        tag,
        statement_cache_channel: shared.statement_cache_channel,
        statement_cache: match NonZeroUsize::new(shared.statement_cache_size) {
            None => StatementCacheSize::Disabled,
            Some(size) => StatementCacheSize::Bounded(size),
        },
    };
    let native = config.is_turso();
    let connector = if native {
        if shared.tls.mode.is_some()
            || shared.tls.ca.is_some()
            || shared.tls.cert.is_some()
            || shared.tls.key.is_some()
        {
            return Err(Failure::Construction(
                "native database paths do not accept TLS options".into(),
            ));
        }
        if shared.connect_timeout.is_some() {
            return Err(Failure::Construction(format!(
                "native database paths do not accept {}",
                DIALECT.option("connect_timeout")
            )));
        }
        if matches!(manager.recycling_method, RecyclingMethod::Clean)
            || manager.statement_cache_channel.is_some()
        {
            return Err(Failure::Construction(
                "native database paths do not support Clean recycling or notification-based \
                 statement cache invalidation"
                    .into(),
            ));
        }
        #[cfg(not(feature = "turso"))]
        return Err(Failure::UnsupportedCapability(
            "this pgorm build does not include the experimental turso feature".into(),
        ));
        #[cfg(feature = "turso")]
        {
            Connector::Plain
        }
    } else {
        shared.tls.connector(&mut config, DIALECT)?
    };
    let secrets = Redactions::from_config(&config);
    if native {
        config
            .turso_read_only()
            .map_err(|error| classify(&pgorm::Error::Postgres(error), &secrets, DIALECT))?;
    } else {
        let opts = match config.get_options() {
            Some(existing) if !existing.trim().is_empty() => {
                format!("{existing} {READ_ONLY_OPTION}")
            }
            _ => READ_ONLY_OPTION.to_owned(),
        };
        config.options(opts);
    }
    let make_hook = |event, callable: &Option<C>| {
        callable
            .as_ref()
            .map(|callable| hook(event, callable, &secrets))
    };
    let post_create = make_hook(HookEvent::PostCreate, &options.post_create);
    let pre_recycle = make_hook(HookEvent::PreRecycle, &options.pre_recycle);
    let post_recycle = make_hook(HookEvent::PostRecycle, &options.post_recycle);
    let build = move |builder: PoolBuilder| {
        let mut builder = builder
            .max_size(options.max_size)
            .runtime(Runtime::Tokio1)
            .wait_timeout(options.wait_timeout)
            .create_timeout(options.create_timeout)
            .recycle_timeout(options.recycle_timeout)
            .queue_mode(options.queue_mode);
        if let Some(h) = post_create {
            builder = builder.post_create(h);
        }
        if let Some(h) = pre_recycle {
            builder = builder.pre_recycle(h);
        }
        if let Some(h) = post_recycle {
            builder = builder.post_recycle(h);
        }
        builder
    };
    let pool = match connector {
        Connector::Plain => pgorm::connect_with(config, NoTls, manager, build),
        Connector::Rustls(tls) => pgorm::connect_with(config, tls, manager, build),
    }
    .map_err(|_| Failure::Construction("invalid database pool configuration".to_owned()))?;
    Ok(Built {
        pool,
        secrets,
        acquire_timeout: options.acquire_timeout,
        native,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_shared(dsn: &str) -> Shared {
        Shared {
            dsn: dsn.to_owned(),
            tls: TlsSettings::default(),
            connect_timeout: None,
            recycling_method: None,
            statement_cache_size: 128,
            statement_cache_channel: None,
        }
    }

    fn sample_options() -> PoolOptions<()> {
        PoolOptions {
            max_size: 2,
            acquire_timeout: Duration::from_secs(30),
            wait_timeout: None,
            create_timeout: None,
            recycle_timeout: None,
            queue_mode: pgorm::QueueMode::Fifo,
            post_create: None,
            pre_recycle: None,
            post_recycle: None,
        }
    }

    fn no_hook(_: HookEvent, (): &(), _: &Redactions) -> pgorm::Hook {
        unreachable!("no hook is configured")
    }

    #[tokio::test]
    async fn read_only_pool_validates_and_builds_lazily() {
        let dsn = "postgres://postgres@db.example.com/bakery?sslmode=disable";
        let built = build_read_only_pool(
            sample_shared(dsn),
            Some("ro".into()),
            &sample_options(),
            no_hook,
        )
        .expect("read-only pool builds lazily");
        assert_eq!(built.pool.tag().as_str(), "ro");
        assert_eq!(built.pool.status().max_size, 2);
        assert_eq!(built.pool.status().size, 0);

        let memory =
            build_read_only_pool(sample_shared(":memory:"), None, &sample_options(), no_hook);
        #[cfg(feature = "turso")]
        assert!(matches!(memory, Err(Failure::Connection(_))));
        #[cfg(not(feature = "turso"))]
        assert!(matches!(memory, Err(Failure::UnsupportedCapability(_))));
    }
}
