# pgorm-protocol

Low-level PostgreSQL wire protocol codecs for pgorm, maintained from
`postgres-protocol`. The upstream revision and import details are recorded in
[UPSTREAM.md](UPSTREAM.md).

Rust code imports it as `pgorm_protocol`. It upgrades `fallible-iterator` to
`0.3` so pgorm, `pgorm-driver`, and its language bindings do not stay pinned on
`fallible-iterator 0.2`.

The original MIT and Apache-2.0 licenses are included in this directory.
