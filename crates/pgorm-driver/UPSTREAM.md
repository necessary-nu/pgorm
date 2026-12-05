# Upstream provenance

- Repository: https://github.com/rust-postgres/rust-postgres
- Revision: `187fa1a7ace846f87269fa1587cf96af88578e73`
- Source directory: `tokio-postgres`
- Upstream package version: `0.7.19`
- Imported: 2026-11-24 (synced 2026-12-05)

This is maintained source in the pgorm workspace. The package and Rust crate
names were changed to `pgorm-driver` and `pgorm_driver`.
The initial import changes dependency wiring and documentation, not PostgreSQL
execution behaviour. Upstream licenses and attribution are retained. The repository-root `THIRD_PARTY`
notice is preserved as `LICENSE-POSTGRESQL`, and its `docker/` authentication
fixtures are preserved under `tests/upstream/`.

For an update, compare the upstream source directory at this revision with the
chosen new revision, apply the relevant changes and tests here, and update this
record after validation. Keep upstream changes separate from native Turso work.

The upstream integration suite is retained as the `upstream` module of the
crate's test binary, behind `upstream-tests`, because it needs a dedicated
PostgreSQL authentication fixture on port 5433. Its sources and setup files
are in `tests/upstream/`. Run it with
`cargo test -p pgorm-driver --features upstream-tests --test it -- upstream::`
after provisioning that fixture. pgorm's existing integration suite exercises
the driver with its normal test database.

The optional experimental `turso` feature adds native execution inside this
driver. Its engine dependencies are unmodified upstream sources from
https://github.com/tursodatabase/turso at
`adf3b41f99ebb6b1cdd1b60ae08b483bc45686fa` (`0.9.0-pre.6`): `turso_pg` in
`postgres/frontend` and `turso_core` in `core`. Both dependencies name the same
revision directly so detached workspaces resolve the same engine. The native
worker, lifecycle integration and error conversion are pgorm changes; no
engine patch or pgwire transport is involved. The compatibility contract is
in `docs/spec/turso.md` at the repository root.
