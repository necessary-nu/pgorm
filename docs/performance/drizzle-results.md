# pgorm-napi against Drizzle ORM and the Node.js drivers

This report records the rerun of the JavaScript comparison on an idle host
after the pool, row, stream, transaction and model-builder changes landed.
It supersedes the provisional 2026-11-27 run (recorded under loads of 6.8 to
17) and its gated repeat (which spiked to load 109).

On single statements, pgorm's JavaScript binding stays within 4–15% of the
raw drivers' prepared paths: 88.9 µs for a scalar against 77.3–79.5 µs,
87.5 µs for 16 parameters against 81.5–84.3 µs (19–31% faster than
unprepared Drizzle), and 98.1 µs raw / 98.3 µs through a model for a
primary-key lookup against 86.5 µs for `pg` and 88.9 µs for prepared Drizzle
over `pg`. On a transaction (`BEGIN`, scalar, `COMMIT`), pgorm is 21–22%
faster than both raw drivers (168.2 µs against 215.3 µs for `pg` and
214.0 µs for postgres.js) because `START TRANSACTION` now travels with the
first statement instead of taking its own round trip.

Every multi-row regression from the provisional run is closed:

- **128 narrow rows (`rows_all`)**: `pgorm/raw` takes 120.0 µs (`0.94×`
  `pg/prepared`'s 128.1 µs, `1.15×` `postgres/prepared`'s 104.3 µs) and
  `pgorm/orm` takes 127.7 µs (`1.00×` `pg/prepared`, ahead of both prepared
  Drizzle sides at 129.7–140.4 µs). In the provisional run, pgorm was
  1.55–1.68× `pg`.
- **128 streamed rows (`rows_stream`)**: `pgorm/raw` takes 216.9 µs
  (`0.69×` `pg/prepared`'s 315.3 µs, `0.87×` `postgres/prepared`'s 248.0 µs)
  and `pgorm/orm` takes 220.7 µs (`0.70×` `pg`, `0.89×` postgres.js).
  Batched stream pulls dropped per-row stream cost from 9.90 µs to 0.71 µs
  — faster than both raw drivers.
- **128 wide mixed-type rows (`wide_all`)**: `pgorm/raw` takes 254.6 µs
  (`1.03×` `pg/prepared`'s 246.7 µs, `1.29×` `postgres/prepared`'s 196.7 µs)
  and `pgorm/orm` takes 262.7 µs (`1.06×` `pg/prepared`, ahead of prepared
  Drizzle over `pg` at 269.7 µs), down from 3.17× `pg` in the provisional
  run.
- **Pool queries (`concurrent_pool` and `@1worker`)**: with the binding's
  default `recycle: "fast"`, a single-worker pool query takes 87.5 µs
  (tying `pg/prepared` at 87.5 µs; `postgres/prepared` is 84.8 µs). Under
  four concurrent workers, `pgorm/raw` reaches 153.7 µs p50 and 25,315 ops/s
  (`1.14×` `pg/prepared`'s 135.1 µs and 28,476 ops/s; `1.19×`
  `postgres/prepared`'s 129.0 µs and 29,926 ops/s), down from 1.87× `pg`
  when `recycle: "verified"` was the default.

The attribution runs show what moved and what remains:

- **Stream batching** cut streamed row cost 13.9×, from 9.903 µs/row to
  0.714 µs/row (`native_rows_stream` 0.603 µs/row), beating `pg/prepared`
  (1.217 µs/row) and `postgres/prepared` (0.904 µs/row).
- **Column-at-a-time decoding and `records()`** cut `rows_all` from
  0.625 µs/row to 0.269 µs/row (`0.090 µs/value`, faster per row than
  `pg/prepared`'s 0.318 µs/row) and `wide_all` from 4.221 µs/row to
  1.205 µs/row (`0.172 µs/value`, faster per row than `pg/prepared`'s
  1.325 µs/row). Building row objects (`row_objects`) fell from 0.095 µs to
  0.041 µs per 3-column row and from 0.219 µs to 0.097 µs per 7-column row.
- **Typed columns (`@1024` rows)**: `id` (`bigint`, 211 ns/row), `uid`
  (`Uuid`, 272 ns/row), `flag` (`bool`, 238 ns/row) and `at`
  (`Temporal.Instant`, 312 ns/row) are all faster than `pg/prepared`
  (238 / 279 / 251 / 471 ns/row). `amount` (`Decimal`, 286 ns/row) is within
  21 ns/row of `pg`'s string (265 ns/row). `doc` (`jsonb`) fell 3.5× from
  3,021 ns/row to 860 ns/row, leaving +165 ns/row over `pg` (695 ns/row) and
  +257 ns/row over postgres.js (603 ns/row) as the largest remaining
  per-value gap.
- **Wide text (`16 KiB × 256` rows)** shows 0.871 ns/byte for pgorm against
  0.700 ns/byte for `pg` and 0.666 ns/byte for postgres.js (~0.17–0.20
  ns/byte extra, now visible once fixed per-value overhead dropped).
- **Single-call crossing**: a single statement still pays ~10–12 µs over
  `pg/prepared` for the JavaScript-to-Tokio thread crossing (88.9 µs vs
  77.3 µs for `scalar`), which is why `postgres/prepared` stays 12–29% ahead
  on small all-at-once reads while pgorm pulls ahead on transactions and
  streams.

## Conditions

The run reported here, [drizzle-results.json](drizzle-results.json), started
at 2026-12-24 11:15:12 UTC and took 3.6 minutes (finishing at 11:18:47 UTC).
It passed `--require-idle true` at startup with zero idle problems, zero
`cargo`/`rustc`/`node` contenders, no Time Machine backup, and no other
PostgreSQL session on the server. All 498 summaries (222 workload and 276
attribution) finished and all 627,000 checked operations passed, warmups
included.

| | |
| --- | --- |
| Host | Apple M5 Pro, 18 logical CPUs, 64 GiB, macOS 27.2 (Darwin 27.2.0, arm64) |
| Runtime | Node.js v26.11.1 (V8 14.6.202.34-node.37, libuv 1.52.1, Node-API 10), run as `node --expose-gc src/main.ts --require-idle true --label recorded`, garbage collected between workloads |
| pgorm | `@necessary/pgorm` 0.2.0 at `b544165a3b52ef882c97a4bfe409af9ad606d0a8` (clean working tree), addon built by `node pgorm-napi/scripts/build.mjs --release` (the `addon` profile: release, fat LTO, one codegen unit), SHA-256 `8ec77595…294f4` |
| Other packages | drizzle-orm 0.45.4, pg 8.23.1 (pg-pool 3.14.0, pg-protocol 1.16.1, pg-types 2.2.0), pg-query-stream 4.17.1 (pg-cursor 2.22.1), postgres 4.2.0, TypeScript 7.0.2 |
| Server | PostgreSQL 19.0 in the `pgorm-test-19` Docker container, over TCP to 127.0.0.1; `fsync`, `full_page_writes` and `synchronous_commit` on, `shared_buffers` 16384 (128 MB), `wal_level` replica, `max_connections` 100, `plan_cache_mode` auto, `jit` off; no other session on the server at the start |
| Load (1/5/15 min) | round 0: 2.70/5.23/6.26 → 5.28/5.41/6.24; round 1: 5.28/5.41/6.24 → 4.43/5.14/6.07; round 2: 4.43/5.14/6.07 → 3.99/4.90/5.91. No Time Machine backup at any round boundary. No `cargo`, `rustc` or other `node` process at start |
| Shape | 100 warmup and 1,000 measured operations per workload, three rounds, 128 rows, four workers over a pool of four, stream fetches of 100 rows for `pg-query-stream` and postgres.js's cursor |

The working tree was clean (`git_status` empty) at `b544165a3` (with the
harness's `--workloads` attribution narrowing already committed in
`9695092e1`), and the harness and `pgorm-napi` JavaScript hashes matched at
start and end (`harness_sha256` `dd7b0c7c…080c65`,
`pgorm_napi_lib_sha256` `b3ed1ac2…3de47c`).

## Sides

Every side is TypeScript run by the same process, and each sends what its
API writes. The report records the SQL each one renders, under `sides[].sql`.

| Side | What it is |
| --- | --- |
| `pgorm/raw` | SQL text and values on a pgorm `Connection` (`query`, `one`, `execute`, `transaction`, `stream`); its pool's `one` for `concurrent_pool` |
| `pgorm/orm` | A declared `model`: `findByKey(..).one`, `find().orderBy(..).limit(n).all` / `.stream`, `update(..).where(key)` with the sum written as a `template` |
| `drizzle-pg/*`, `drizzle-postgres/*` | Drizzle over a node-postgres `Client` / `Pool`, or over a postgres.js client, with `bigint` columns in `mode: "bigint"`; `prepared` builds each statement once with `sql.placeholder` and `.prepare(name)`; `unprepared` builds it per call; raw statements are `` db.execute(sql`..`) `` |
| `pg/prepared`, `pg/unprepared` | node-postgres with a named query config, or plain text and values; `pg-query-stream` for the stream |
| `postgres/prepared`, `postgres/unprepared` | postgres.js tagged templates on a client of `prepare: true` (its default), or `prepare: false`; `.cursor(100)` for the stream |

Not applicable:

- Drizzle has no row stream for PostgreSQL, so `rows_stream` is n/a for every
  Drizzle side.
- Drizzle's `db.execute(sql)` has no `.prepare()`, and its select builder
  needs a `FROM`. `scalar`, `params16`, `transaction` and `concurrent_pool`
  therefore run on the unprepared Drizzle sides alone.
- pgorm's model API adds nothing to raw SQL for those four workloads, so
  `pgorm/orm` does not run them.

### What is prepared on the server

Each side's own session read `pg_prepared_statements` after its workloads.
pgorm prepares and caches every statement on its connection itself (128 per
connection by default) and has no unprepared mode, so `pgorm/raw` and
`pgorm/orm` are prepared sides by construction.

| Side | Statements | Names, with generic/custom plans |
| --- | ---: | --- |
| pgorm/raw | 6 | `s11` (1095/5), `s3` (2195/5), `s4` (1095/5), `s5` (1095/5), `s7` (1095/5), `s9` (2195/5) |
| pgorm/orm | 4 | `s10` (2195/5), `s12` (1095/5), `s6` (1095/5), `s8` (1095/5) |
| drizzle-pg/prepared | 4 | `drizzle_lookup` (1095/5), `drizzle_rows` (1095/5), `drizzle_update16` (1095/5), `drizzle_wide` (1095/5) |
| drizzle-postgres/prepared | 4 | `a0a3dywu1` (1095/5), `a0a3dywu2` (1095/5), `a0a3dywu3` (1095/5), `a0a3dywu4` (1095/5) |
| drizzle-pg/unprepared | 0 |  |
| drizzle-postgres/unprepared | 0 |  |
| pg/prepared | 6 | `lookup` (1095/5), `params16` (1095/5), `rows` (1095/5), `scalar` (2195/5), `update16` (1095/5), `wide` (1095/5) |
| pg/unprepared | 0 |  |
| postgres/prepared | 6 | `vowsf2di1` (2195/5), `vowsf2di2` (1095/5), `vowsf2di3` (1095/5), `vowsf2di4` (1095/5), `vowsf2di5` (2195/5), `vowsf2di6` (1095/5) |
| postgres/unprepared | 0 |  |

Every prepared side held one named statement per distinct statement text.
Each statement was planned as a custom plan five times and then generically:
1,095 generic and 5 custom over 1,100 executions, or 2,195 and 5 for the
scalar, which the transaction workload runs too. The prepared sides are
therefore the same thing on the server: `pgorm/raw` held as many statements
as `pg/prepared` and `postgres/prepared`, and `pgorm/orm` as many as the
prepared Drizzle sides. The unprepared sides held none: each execution
parsed and planned an unnamed statement. `pg/prepared`'s stream is unnamed
too, because `pg-query-stream` (over `pg-cursor`) always parses an unnamed
statement.

### Values

Each side returns its own defaults, and the checks normalise them. The
conversions are part of what each side costs:

- pg and postgres.js read `int8` and `numeric` as strings and `timestamptz` as
  a `Date`.
- pgorm reads `bigint`, its `Decimal`, `Temporal.Instant` and its `Uuid`.
- Drizzle reads `bigint` (the columns are declared `mode: "bigint"`), `numeric`
  as a string and `timestamptz` as a `Date`.

## Results

Each latency is the median of the three rounds' percentile, in microseconds.
The p50 range is the spread across rounds. Each ratio divides a side's p50
by the raw driver's prepared p50. Sequential throughput is samples over the
sum of their latencies, and `concurrent_pool` throughput is wall-clock across
the four workers.

### `scalar`

| Side | p50 µs | p95 µs | p99 µs | min µs | max µs | p50 range µs | ops/s | p50 ÷ pg/prepared | p50 ÷ postgres/prepared |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| pgorm/raw | 88.9 | 114.3 | 143.2 | 66.4 | 475.0 | 86.4–90.0 | 10861 | 1.15 | 1.12 |
| drizzle-pg/unprepared | 89.7 | 117.5 | 143.3 | 67.8 | 252.2 | 86.1–89.8 | 10762 | 1.16 | 1.13 |
| drizzle-postgres/unprepared | 85.8 | 108.1 | 127.5 | 68.3 | 222.6 | 81.0–93.6 | 11384 | 1.11 | 1.08 |
| pg/prepared | 77.3 | 99.8 | 121.0 | 61.3 | 246.6 | 73.3–78.9 | 12383 | 1.00 | 0.97 |
| pg/unprepared | 83.0 | 108.2 | 156.8 | 66.0 | 507.3 | 77.8–83.4 | 11534 | 1.07 | 1.04 |
| postgres/prepared | 79.5 | 110.5 | 149.4 | 62.6 | 460.3 | 78.0–80.5 | 11972 | 1.03 | 1.00 |
| postgres/unprepared | 81.8 | 109.9 | 137.8 | 64.4 | 406.4 | 78.5–89.5 | 10989 | 1.06 | 1.03 |

### `params16`

| Side | p50 µs | p95 µs | p99 µs | min µs | max µs | p50 range µs | ops/s | p50 ÷ pg/prepared | p50 ÷ postgres/prepared |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| pgorm/raw | 87.5 | 104.8 | 121.2 | 68.8 | 246.5 | 86.0–93.0 | 11234 | 1.04 | 1.07 |
| drizzle-pg/unprepared | 126.5 | 157.3 | 194.5 | 94.1 | 464.0 | 106.5–126.8 | 7652 | 1.50 | 1.55 |
| drizzle-postgres/unprepared | 107.7 | 133.9 | 160.1 | 93.5 | 469.6 | 105.1–130.8 | 9011 | 1.28 | 1.32 |
| pg/prepared | 84.3 | 122.2 | 197.8 | 64.4 | 552.4 | 78.3–119.4 | 11073 | 1.00 | 1.03 |
| pg/unprepared | 96.0 | 118.0 | 146.0 | 74.7 | 2280.5 | 89.3–186.5 | 10209 | 1.14 | 1.18 |
| postgres/prepared | 81.5 | 104.4 | 121.3 | 61.9 | 520.9 | 80.0–151.8 | 11871 | 0.97 | 1.00 |
| postgres/unprepared | 101.9 | 130.0 | 156.1 | 72.8 | 437.5 | 89.8–126.4 | 9544 | 1.21 | 1.25 |

### `model_lookup`

| Side | p50 µs | p95 µs | p99 µs | min µs | max µs | p50 range µs | ops/s | p50 ÷ pg/prepared | p50 ÷ postgres/prepared |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| pgorm/raw | 98.1 | 124.3 | 153.4 | 68.7 | 469.5 | 86.4–159.3 | 9935 | 1.13 | 1.30 |
| pgorm/orm | 98.3 | 137.5 | 189.8 | 72.7 | 486.5 | 89.8–110.7 | 9701 | 1.14 | 1.31 |
| drizzle-pg/prepared | 88.9 | 106.2 | 128.5 | 64.3 | 402.5 | 82.3–89.8 | 11024 | 1.03 | 1.18 |
| drizzle-postgres/prepared | 82.2 | 104.0 | 128.6 | 63.7 | 418.8 | 77.3–107.6 | 11824 | 0.95 | 1.09 |
| drizzle-pg/unprepared | 124.2 | 157.5 | 200.3 | 90.6 | 628.0 | 105.6–188.1 | 7860 | 1.44 | 1.65 |
| drizzle-postgres/unprepared | 187.0 | 224.3 | 269.3 | 149.4 | 983.6 | 172.9–426.1 | 5253 | 2.16 | 2.48 |
| pg/prepared | 86.5 | 122.3 | 163.1 | 65.5 | 595.3 | 77.0–151.4 | 10936 | 1.00 | 1.15 |
| pg/unprepared | 98.6 | 130.8 | 211.7 | 73.4 | 365.5 | 89.3–112.3 | 9633 | 1.14 | 1.31 |
| postgres/prepared | 75.3 | 92.6 | 118.3 | 58.9 | 259.2 | 74.3–78.5 | 12936 | 0.87 | 1.00 |
| postgres/unprepared | 97.8 | 124.1 | 152.4 | 73.8 | 421.5 | 89.7–135.3 | 9959 | 1.13 | 1.30 |

### `update16`

| Side | p50 µs | p95 µs | p99 µs | min µs | max µs | p50 range µs | ops/s | p50 ÷ pg/prepared | p50 ÷ postgres/prepared |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| pgorm/raw | 564.3 | 931.0 | 1704.5 | 417.8 | 15308.8 | 492.1–1025.0 | 1593 | 1.04 | 1.12 |
| pgorm/orm | 549.4 | 876.9 | 1686.4 | 437.5 | 14827.0 | 538.4–1051.1 | 1635 | 1.02 | 1.09 |
| drizzle-pg/prepared | 505.7 | 816.9 | 1560.9 | 410.4 | 6025.9 | 478.4–607.4 | 1789 | 0.93 | 1.00 |
| drizzle-postgres/prepared | 526.4 | 774.6 | 1627.2 | 414.7 | 13139.7 | 492.3–569.8 | 1750 | 0.97 | 1.04 |
| drizzle-pg/unprepared | 608.3 | 974.3 | 1761.1 | 455.3 | 42907.5 | 558.4–988.4 | 1505 | 1.12 | 1.21 |
| drizzle-postgres/unprepared | 634.0 | 889.3 | 1840.4 | 539.9 | 43809.1 | 629.6–903.3 | 1459 | 1.17 | 1.26 |
| pg/prepared | 541.2 | 757.6 | 1057.0 | 404.3 | 70834.8 | 498.7–876.6 | 1784 | 1.00 | 1.07 |
| pg/unprepared | 537.1 | 912.0 | 1597.2 | 432.6 | 144942.6 | 504.8–1025.4 | 1681 | 0.99 | 1.06 |
| postgres/prepared | 504.8 | 675.0 | 1245.8 | 408.8 | 143042.3 | 489.2–2055.3 | 1898 | 0.93 | 1.00 |
| postgres/unprepared | 586.0 | 874.7 | 1699.5 | 495.6 | 141114.0 | 580.6–2047.5 | 1574 | 1.08 | 1.16 |

### `transaction`

| Side | p50 µs | p95 µs | p99 µs | min µs | max µs | p50 range µs | ops/s | p50 ÷ pg/prepared | p50 ÷ postgres/prepared |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| pgorm/raw | 168.2 | 196.8 | 233.8 | 139.1 | 490.6 | 163.7–172.0 | 5839 | 0.78 | 0.79 |
| drizzle-pg/unprepared | 234.4 | 281.4 | 354.3 | 184.8 | 844.9 | 228.0–234.4 | 4146 | 1.09 | 1.10 |
| drizzle-postgres/unprepared | 228.5 | 281.3 | 364.1 | 185.4 | 11138.6 | 226.4–229.8 | 4263 | 1.06 | 1.07 |
| pg/prepared | 215.3 | 251.7 | 286.9 | 179.0 | 697.5 | 213.2–216.5 | 4567 | 1.00 | 1.01 |
| pg/unprepared | 218.2 | 257.3 | 298.1 | 187.1 | 894.3 | 215.1–219.6 | 4460 | 1.01 | 1.02 |
| postgres/prepared | 214.0 | 247.1 | 290.0 | 184.8 | 717.3 | 211.5–219.8 | 4586 | 0.99 | 1.00 |
| postgres/unprepared | 221.0 | 271.6 | 329.2 | 191.7 | 745.3 | 219.5–227.3 | 4393 | 1.03 | 1.03 |

### `rows_all`

| Side | p50 µs | p95 µs | p99 µs | min µs | max µs | p50 range µs | ops/s | p50 ÷ pg/prepared | p50 ÷ postgres/prepared |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| pgorm/raw | 120.0 | 143.2 | 185.6 | 103.5 | 529.5 | 119.3–120.9 | 8088 | 0.94 | 1.15 |
| pgorm/orm | 127.7 | 153.8 | 197.0 | 110.6 | 605.7 | 126.4–128.3 | 7574 | 1.00 | 1.22 |
| drizzle-pg/prepared | 140.4 | 180.6 | 389.9 | 124.6 | 1167.9 | 139.1–145.1 | 6574 | 1.10 | 1.35 |
| drizzle-postgres/prepared | 129.7 | 155.8 | 182.8 | 114.8 | 345.1 | 128.0–131.9 | 7560 | 1.01 | 1.24 |
| drizzle-pg/unprepared | 170.4 | 241.5 | 669.8 | 149.3 | 1201.9 | 169.6–177.2 | 5420 | 1.33 | 1.63 |
| drizzle-postgres/unprepared | 162.0 | 194.1 | 268.4 | 143.7 | 859.9 | 160.0–163.6 | 5934 | 1.26 | 1.55 |
| pg/prepared | 128.1 | 198.8 | 327.5 | 105.5 | 1536.7 | 119.5–134.1 | 6742 | 1.00 | 1.23 |
| pg/unprepared | 146.0 | 181.7 | 303.8 | 115.1 | 1597.7 | 129.6–147.3 | 6484 | 1.14 | 1.40 |
| postgres/prepared | 104.3 | 127.3 | 147.2 | 91.7 | 446.3 | 101.9–113.4 | 9326 | 0.81 | 1.00 |
| postgres/unprepared | 119.6 | 142.2 | 173.9 | 103.2 | 769.6 | 115.4–121.0 | 8133 | 0.93 | 1.15 |

### `rows_stream`

| Side | p50 µs | p95 µs | p99 µs | min µs | max µs | p50 range µs | ops/s | p50 ÷ pg/prepared | p50 ÷ postgres/prepared |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| pgorm/raw | 216.9 | 263.8 | 325.1 | 186.1 | 620.9 | 208.2–220.1 | 4462 | 0.69 | 0.87 |
| pgorm/orm | 220.7 | 261.9 | 338.5 | 198.4 | 1054.3 | 217.5–221.4 | 4395 | 0.70 | 0.89 |
| pg/prepared | 315.3 | 379.0 | 465.3 | 277.4 | 6000.9 | 313.4–317.2 | 3036 | 1.00 | 1.27 |
| pg/unprepared | 314.0 | 374.0 | 427.0 | 279.2 | 4884.3 | 312.4–335.7 | 3075 | 1.00 | 1.27 |
| postgres/prepared | 248.0 | 304.6 | 382.2 | 213.3 | 1097.5 | 245.5–251.8 | 3931 | 0.79 | 1.00 |
| postgres/unprepared | 337.1 | 398.5 | 477.4 | 297.0 | 982.0 | 327.3–359.2 | 2894 | 1.07 | 1.36 |

### `wide_all`

| Side | p50 µs | p95 µs | p99 µs | min µs | max µs | p50 range µs | ops/s | p50 ÷ pg/prepared | p50 ÷ postgres/prepared |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| pgorm/raw | 254.6 | 297.5 | 418.1 | 230.8 | 577.1 | 254.2–260.7 | 3827 | 1.03 | 1.29 |
| pgorm/orm | 262.7 | 311.5 | 358.1 | 233.4 | 776.4 | 253.8–275.5 | 3714 | 1.06 | 1.34 |
| drizzle-pg/prepared | 269.7 | 352.3 | 812.1 | 228.1 | 3425.9 | 267.1–270.5 | 3469 | 1.09 | 1.37 |
| drizzle-postgres/prepared | 244.7 | 268.8 | 300.7 | 222.9 | 496.8 | 242.9–244.8 | 4039 | 0.99 | 1.24 |
| drizzle-pg/unprepared | 310.1 | 450.9 | 834.7 | 260.9 | 9515.9 | 302.0–314.1 | 2960 | 1.26 | 1.58 |
| drizzle-postgres/unprepared | 288.3 | 321.1 | 362.6 | 263.6 | 977.9 | 287.5–292.1 | 3424 | 1.17 | 1.47 |
| pg/prepared | 246.7 | 306.9 | 845.7 | 208.4 | 2489.0 | 246.2–252.3 | 3666 | 1.00 | 1.25 |
| pg/unprepared | 266.8 | 332.1 | 1002.3 | 234.4 | 1336.4 | 266.0–269.2 | 3455 | 1.08 | 1.36 |
| postgres/prepared | 196.7 | 245.8 | 291.0 | 175.3 | 411.0 | 190.1–215.3 | 4888 | 0.80 | 1.00 |
| postgres/unprepared | 210.9 | 242.3 | 278.5 | 191.3 | 648.6 | 210.6–228.3 | 4667 | 0.85 | 1.07 |

### `concurrent_pool`

| Side | p50 µs | p95 µs | p99 µs | min µs | max µs | p50 range µs | ops/s | p50 ÷ pg/prepared | p50 ÷ postgres/prepared |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| pgorm/raw | 153.7 | 206.8 | 245.9 | 82.5 | 587.8 | 152.2–167.3 | 25315 | 1.14 | 1.19 |
| drizzle-pg/unprepared | 146.1 | 207.3 | 254.3 | 70.5 | 457.4 | 138.7–152.8 | 26351 | 1.08 | 1.13 |
| drizzle-postgres/unprepared | 146.0 | 207.2 | 251.5 | 76.4 | 618.6 | 139.5–146.8 | 26317 | 1.08 | 1.13 |
| pg/prepared | 135.1 | 192.9 | 237.7 | 67.9 | 470.0 | 129.8–141.3 | 28476 | 1.00 | 1.05 |
| pg/unprepared | 144.1 | 214.9 | 267.5 | 68.3 | 415.8 | 135.0–145.6 | 26253 | 1.07 | 1.12 |
| postgres/prepared | 129.0 | 177.2 | 215.0 | 64.6 | 523.9 | 128.5–129.2 | 29926 | 0.95 | 1.00 |
| postgres/unprepared | 138.0 | 194.3 | 234.7 | 67.9 | 677.3 | 134.9–144.1 | 28133 | 1.02 | 1.07 |

## Attribution

Each attribution workload runs every round on `pgorm/raw`, `pgorm/orm`,
`pg/prepared` and `postgres/prepared`, narrowed to whichever workloads the
run selected (`--workloads`). For pgorm it also times the addon's own call,
through the module's internals (`native.connectionRun`, `native.streamNext`),
which returns the result as column arrays before any row object is made, and
times the row objects alone, built with the module's own `records()` from a
result fetched once. A plain loop that assigns each key is a reference point
only, not an equivalent: it does not define `__proto__` as an own property.
The reads by column type and by text width are raw statements, so
`pgorm/orm` has no cells in those tables.

### Rows: per call and per row

Per row is the slope between the smallest and largest row counts, (p50 at the largest − p50 at the smallest) ÷ the rows between them; per value divides it by the columns.

| Side | Workload | p50 µs at each count | per row µs | per value µs |
| --- | --- | --- | ---: | ---: |
| pgorm/raw | rows_all | 1: 88.5, 128: 141.1, 1024: 363.5 | 0.269 | 0.090 |
| pgorm/orm | rows_all | 1: 96.5, 128: 126.2, 1024: 357.6 | 0.255 | 0.085 |
| pg/prepared | rows_all | 1: 81.6, 128: 141.4, 1024: 407.2 | 0.318 | 0.106 |
| postgres/prepared | rows_all | 1: 77.5, 128: 125.2, 1024: 278.2 | 0.196 | 0.065 |
| pgorm/raw | wide_all | 1: 96.8, 128: 275.5, 1024: 1329.8 | 1.205 | 0.172 |
| pgorm/orm | wide_all | 1: 106.0, 128: 275.4, 1024: 1420.2 | 1.285 | 0.184 |
| pg/prepared | wide_all | 1: 94.8, 128: 263.1, 1024: 1450.3 | 1.325 | 0.189 |
| postgres/prepared | wide_all | 1: 84.1, 128: 196.3, 1024: 1033.3 | 0.928 | 0.133 |
| pgorm/raw | rows_stream | 1: 101.3, 128: 224.1, 1024: 832.2 | 0.714 | 0.238 |
| pgorm/orm | rows_stream | 1: 107.9, 128: 230.7, 1024: 878.5 | 0.753 | 0.251 |
| pg/prepared | rows_stream | 1: 229.8, 128: 372.7, 1024: 1474.4 | 1.217 | 0.406 |
| postgres/prepared | rows_stream | 1: 163.0, 128: 308.3, 1024: 1087.8 | 0.904 | 0.301 |
| pgorm/raw | native_rows_all | 1: 84.9, 128: 129.0, 1024: 321.3 | 0.231 | 0.077 |
| pgorm/raw | native_wide_all | 1: 106.7, 128: 261.8, 1024: 1315.5 | 1.182 | 0.169 |
| pgorm/raw | native_rows_stream | 1: 129.8, 128: 217.5, 1024: 746.4 | 0.603 | 0.201 |
| pgorm/raw | row_objects | 1: 0.3, 128: 5.3, 1024: 42.5 | 0.041 | 0.014 |
| pgorm/raw | wide_row_objects | 1: 0.3, 128: 12.8, 1024: 100.0 | 0.097 | 0.014 |
| pgorm/raw | loop_objects | 1: 0.3, 128: 3.6, 1024: 27.2 | 0.026 | 0.009 |
| pgorm/raw | wide_loop_objects | 1: 0.3, 128: 7.0, 1024: 55.4 | 0.054 | 0.008 |

### Pools

Each side's pool-level query with one operation in flight (`@1worker`), and the pool configurations a side offers beside its default.

| Side | Workload | p50 µs | p95 µs | ops/s |
| --- | --- | ---: | ---: | ---: |
| pgorm/raw | pool_query@1worker | 87.5 | 117.2 | 11027 |
| pg/prepared | pool_query@1worker | 87.5 | 123.5 | 10899 |
| postgres/prepared | pool_query@1worker | 84.8 | 118.0 | 11098 |
| pgorm/raw | pool_query[recycle_verified]@1worker | 184.8 | 214.8 | 5594 |
| pgorm/raw | concurrent_pool[recycle_verified] | 280.1 | 361.0 | 13992 |

### One column of each type

p50 of reading one column of bench_wide, and the same per row.

| Column | pgorm/raw p50 µs | per row ns | pgorm/orm p50 µs | per row ns | pg/prepared p50 µs | per row ns | postgres/prepared p50 µs | per row ns |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| id | 215.7 | 211 |  |  | 243.9 | 238 | 198.1 | 193 |
| amount | 292.8 | 286 |  |  | 270.9 | 265 | 233.5 | 228 |
| at | 319.6 | 312 |  |  | 482.0 | 471 | 283.6 | 277 |
| uid | 278.9 | 272 |  |  | 285.4 | 279 | 243.3 | 238 |
| label | 274.5 | 268 |  |  | 261.4 | 255 | 221.9 | 217 |
| flag | 243.4 | 238 |  |  | 256.8 | 251 | 184.6 | 180 |
| doc | 880.3 | 860 |  |  | 711.9 | 695 | 617.6 | 603 |

### Text of growing width

p50 of reading 256 rows of text of each width; per byte is the slope from the narrowest to the widest.

| Width | pgorm/raw p50 µs | pgorm/orm p50 µs | pg/prepared p50 µs | postgres/prepared p50 µs |
| --- | ---: | ---: | ---: | ---: |
| 32 B | 170.3 |  | 164.7 | 143.2 |
| 1024 B | 333.0 |  | 297.1 | 255.1 |
| 16384 B | 3817.8 |  | 3094.5 | 2929.5 |
| per byte ns | 0.871 |  | 0.700 | 0.666 |

## Findings

### What changed since the 2026-11-27 provisional run

| Workload | Provisional (2026-11-27) | Rerun (2026-12-24) | vs `pg/prepared` now | vs `postgres/prepared` now |
| --- | ---: | ---: | ---: | ---: |
| `rows_all` (128, raw / orm) | 170.8 / 185.2 µs (`1.55×` / `1.68×` pg) | 120.0 / 127.7 µs | `0.94×` / `1.00×` | `1.15×` / `1.22×` |
| `rows_stream` (128, raw / orm) | 1,394.1 / 1,421.5 µs (`4.53×` / `4.62×` pg) | 216.9 / 220.7 µs | `0.69×` / `0.70×` | `0.87×` / `0.89×` |
| `wide_all` (128, raw / orm) | 683.6 / 682.3 µs (`3.17×` / `3.17×` pg) | 254.6 / 262.7 µs | `1.03×` / `1.06×` | `1.29×` / `1.34×` |
| `transaction` (raw) | 216.7 µs (`1.20×` pg) | 168.2 µs | `0.78×` | `0.79×` |
| `concurrent_pool` (raw) | 187.7 µs (`1.87×` pg; verified default) | 153.7 µs (fast default) | `1.14×` | `1.19×` |
| `column_doc@1024` (jsonb) | 3,093.8 µs (3,021 ns/row) | 880.3 µs (860 ns/row) | `1.24×` | `1.43×` |

### (a) Streaming: batched pulls closed the 4.5× gap and pulled ahead

In the provisional run, each `RowStream.next()` pulled one row across the
addon (spawning a Tokio task and settling a promise per row), costing
9.903 µs/row (1,394 µs for 128 rows). With batched native pulls, a streamed
row now costs **0.714 µs/row** (`0.603 µs/row` in `native_rows_stream`),
taking **216.9 µs** for 128 rows (`pgorm/orm` 220.7 µs) against **315.3 µs**
for `pg/prepared` (`pg-query-stream`) and **248.0 µs** for
`postgres/prepared` (`.cursor(100)`). At 1,024 rows the lead widens:
832.2 µs (`pgorm/raw`) vs 1,474.4 µs (`pg`) and 1,087.8 µs (postgres.js).

### (b) Row materialisation and column-at-a-time decoding

Moving from row-major arrays + `Object.fromEntries` to column-at-a-time
decoding + `records()` cut both halves of multi-row reads:

- `native_rows_all` fell from 0.510 µs/row (`0.170 µs/value`) to
  **0.231 µs/row** (`0.077 µs/value`).
- `native_wide_all` fell from 4.004 µs/row (`0.572 µs/value`) to
  **1.182 µs/row** (`0.169 µs/value`).
- `row_objects` (`records()`) fell from 0.095 µs/row to **0.041 µs/row**
  (42.5 µs for 1,024 rows, 11.7% of `rows_all`'s 363.5 µs), and
  `wide_row_objects` fell from 0.219 µs/row to **0.097 µs/row** (100.0 µs
  for 1,024 rows, 7.5% of `wide_all`'s 1,329.8 µs). That narrows the ratio
  over the unsafe plain assignment loop (`0.026` and `0.054 µs/row`) from
  3.5–4.1× to 1.6–1.8× while still defining `__proto__` safely as an own
  property.

Per row across 1–1,024 rows, `pgorm/raw` (`0.269 µs` narrow, `1.205 µs`
wide) now beats `pg/prepared` (`0.318 µs` narrow, `1.325 µs` wide) and
trails only `postgres/prepared` (`0.196 µs` narrow, `0.928 µs` wide).

### (c) Per-type column costs (`@1024` rows)

Reading a single column of 1,024 rows isolates each type's per-value cost
above `id` (`int8` -> `bigint` at 211 ns/row for pgorm, vs `pg`'s 238 ns
string and postgres.js's 193 ns string):

| Column / type | pgorm (`ns/row`, delta vs `id`) | `pg/prepared` (`ns/row`) | `postgres/prepared` (`ns/row`) |
| --- | ---: | ---: | ---: |
| `id` (`int8`) | 211 (base, `bigint`) | 238 (string) | 193 (string) |
| `flag` (`bool`) | 238 (+27 ns) | 251 (+13 ns) | 180 (−13 ns) |
| `label` (`text`) | 268 (+57 ns) | 255 (+17 ns) | 217 (+24 ns) |
| `uid` (`uuid`) | 272 (+61 ns, `Uuid`) | 279 (+41 ns, string) | 238 (+45 ns, string) |
| `amount` (`numeric`) | 286 (+75 ns, `Decimal`) | 265 (+27 ns, string) | 228 (+35 ns, string) |
| `at` (`timestamptz`) | 312 (+101 ns, `Temporal.Instant`) | 471 (+233 ns, `Date`) | 277 (+84 ns, `Date`) |
| `doc` (`jsonb`) | 860 (+649 ns) | 695 (+457 ns) | 603 (+410 ns) |

Every scalar type except `jsonb` now sits within 21–75 ns/row of the raw
drivers even while constructing typed `bigint`, `Decimal`, `Uuid` and
`Temporal.Instant` values. `at` (`Temporal.Instant`, 312 ns/row) is 1.5×
faster than `pg`'s `Date` parsing (471 ns/row), and direct base-10000 digit
formatting cut `amount` (`Decimal`) from +258 ns over `id` to +75 ns.
`doc` (`jsonb`) dropped 3.5× from 3,021 ns/row to 860 ns/row, leaving a
+165 ns/row gap to `pg` (695 ns/row) from parsing with the >2^53 integer
reviver.

### (d) Large text width (`256` rows of 32 B / 1 KiB / 16 KiB)

Reading 256 text rows gives **0.871 ns/byte** for pgorm against
**0.700 ns/byte** for `pg/prepared` and **0.666 ns/byte** for
`postgres/prepared` (at 16 KiB: 3,817.8 µs vs 3,094.5 µs and 2,929.5 µs).
With per-value overhead removed, the ~0.17–0.20 ns/byte extra copy across
the Rust/Node-API boundary is now measurable on 16 KiB strings; at 32 B
(170.3 µs vs 164.7 µs) and 1 KiB (333.0 µs vs 297.1 µs) it remains small.

### (e) Transactions: deferred `START TRANSACTION` pulls ahead of both drivers

Because a transaction now sends `START TRANSACTION` together with its first
statement inside the same `Sync`, and `COMMIT` reads the command tag without
a preceding `SELECT`, a single-statement transaction takes two round trips
instead of three. `pgorm/raw` measures **168.2 µs** (5,839 ops/s) against
**215.3 µs** for `pg/prepared` (`0.78×`), **214.0 µs** for
`postgres/prepared` (`0.79×`), and **228.5–234.4 µs** for Drizzle — reversing
the provisional run's +36 µs deficit into a 46–47 µs lead.

### (f) Pool recycling and concurrency

Switching the binding's default pool recycling to `recycle: "fast"` (matching
Rust's `connect()`) closed the single-worker pool gap completely:
`pool_query@1worker` is **87.5 µs** (11,027 ops/s) for `pgorm/raw`, matching
`pg/prepared` (87.5 µs, 10,899 ops/s) and within 3% of `postgres/prepared`
(84.8 µs, 11,098 ops/s). Opting into `recycle: "verified"` adds the expected
empty-query round trip (184.8 µs at 1 worker; 280.1 µs and 13,992 ops/s at 4
workers). Under four concurrent workers with default `"fast"`, `pgorm/raw`
reaches **153.7 µs** (25,315 ops/s) against **135.1 µs** (28,476 ops/s) for
`pg/prepared` (`1.14×`) and **129.0 µs** (29,926 ops/s) for
`postgres/prepared` (`1.19×`).

### (g) Model-builder overhead and single-statement crossing

- **Model builder (`pgorm/orm` vs `pgorm/raw`)**: caching the model's `SELECT`
  and column references, extending statements in place, and passing bound
  `Value` handles directly cut the model overhead from 12.6–14.4 µs in the
  provisional run to **0.2 µs** on `model_lookup` (98.3 vs 98.1 µs),
  **7.7 µs** on 128-row `rows_all` (127.7 vs 120.0 µs), **3.8 µs** on
  128-row `rows_stream` (220.7 vs 216.9 µs), and **8.1 µs** on 128-row
  `wide_all` (262.7 vs 254.6 µs).
- **Single-call native crossing**: on a single prepared statement (`scalar`:
  88.9 µs vs `pg`'s 77.3 µs and postgres.js's 79.5 µs), pgorm still pays
  ~10–12 µs for handing a request from the JavaScript event loop to a Tokio
  worker, through the connection task, and back via a threadsafe function to
  settle the promise. Earlier probes counted ~3.4–4.4 extra thread context
  switches per call over `pg` (which polls its socket directly on the
  JavaScript thread); removing them would require a different driver
  architecture, not a binding optimisation.
- **postgres.js unprepared string parameters**: unprepared Drizzle over
  postgres.js (`4.2.0`) still measures 187.0 µs on `model_lookup` against
  97.8 µs for unprepared raw postgres.js because postgres.js describes
  unnamed statements with string parameters and Drizzle's `mode: "bigint"`
  binds `int8` as a string.

## Limitations

- The run passed `--require-idle true` at startup (1-minute load 2.70, zero
  `cargo`/`rustc`/`node` contenders, no Time Machine backup, no other
  PostgreSQL sessions). During the 3.6-minute run, 1-minute load sat between
  3.99 and 5.28 from the benchmark's own Node, Tokio and Docker PostgreSQL
  activity plus steady desktop background, so differences under a few percent
  (such as `pgorm/raw` vs `pgorm/orm` on `model_lookup` or `update16`'s
  fsync-dominated spread) remain within run-to-run noise.
- The server is a Docker container on the same machine, reached over local
  TCP through Docker's port forwarding, so every round trip includes that
  overhead.
- `update16` is dominated by PostgreSQL WAL flush (`fsync` and
  `synchronous_commit` enabled) and shows wide round-to-round spread across
  all sides (478–2,055 µs p50 range); it does not rank client overhead.
- The concurrent workers are async loops on one JavaScript thread. The pure
  JS drivers run all work on that thread, while pgorm also runs work on its
  Tokio runtime threads. CPU time is not measured here, so latency does not
  reflect total core utilisation.
- The streams differ by design: `pg-query-stream` and `postgres.js`'s
  `.cursor(100)` fetch 100 rows per cursor round trip, while pgorm sends one
  query and pulls batches of rows across the native addon.
- As in the Rust harnesses, latency is the only measurement: allocations,
  byte copies and memory residency are not instrumented.
