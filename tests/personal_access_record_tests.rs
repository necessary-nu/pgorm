#![cfg(feature = "with-json")]
//! The pgAudit access-record migration, its drift test, `verify`'s pgAudit
//! gaps, and a live PostgreSQL 19 + pgAudit test proving which statements are
//! recorded, which are not, that table-form `COPY` is recorded as `COPY`,
//! that generated layer functions are recorded by the statements inside them,
//! and that bound parameter values never appear in the audit log.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use futures::{SinkExt, TryStreamExt};
use pgorm::personal::{
    ActivityDef, CategoryDef, Erase, FunctionSecurity, Gap, Gate, HoldDef, Inventory, LayerSource,
    Link, PERSONAL_DATA_AUDIT_LINE, Period, PersonalError, PseudonymKey, RecipientDef,
    RecipientKind, Retain, SubjectValue,
};
use pgorm::pgorm_query::{ColumnType, CopyFromStatement, CopyText, CopyToStatement, Name, Query};
use pgorm::{
    Bytes, ColumnTypeExt, Config, Connection, CopyConnection, DatabaseConnection, Error,
    MigrationFile, Schema, TableColumn, TableShape, Transact, connect,
};
use sha2::{Digest, Sha256};

use crate::common::{TestContext, setup::scoped_db_name};
use crate::personal_declare_tests::{same, table};
use crate::personal_layer_tests::{educator, school};

fn audited_inventory(tables: Vec<TableShape>, role: &str) -> Inventory {
    let mut builder = Inventory::new();
    for shape in tables {
        builder = builder.shape(shape);
    }
    builder
        .functions(FunctionSecurity::Definer)
        .evidence(Period::Years(3), HoldDef::new("consent_records"))
        .access_record(role)
        .build()
        .expect("the audited inventory builds")
}

fn plain_table(name: &str) -> TableShape {
    TableShape::new(
        table(name),
        vec![
            TableColumn::new("id", ColumnType::Integer.def()),
            TableColumn::new("note", ColumnType::Text.def().nullable()),
        ],
    )
    .and_then(|shape| shape.with_primary_key(&["id"]))
    .expect("a plain table")
    .no_personal_data()
}

fn school_with_plain() -> Vec<TableShape> {
    let mut tables = school();
    tables.push(plain_table("plain_log"));
    tables
}

fn shrunk_educator() -> Result<TableShape, Error> {
    let teaching = ActivityDef::new("teaching", ["teaching"], Gate::None, Vec::<String>::new())
        .with_recipient(RecipientDef::new(
            "hosting",
            RecipientKind::Processor,
            ["AU"],
        ));
    TableShape::new(
        table("educator"),
        vec![
            TableColumn::new("id", ColumnType::BigInteger.def().subject(educator())),
            TableColumn::new("name", ColumnType::Text.def().nullable()),
            TableColumn::new(
                "email",
                ColumnType::Text.def().nullable().personal(
                    CategoryDef::personal(
                        "contact_email",
                        [teaching],
                        Retain::UntilErasure,
                        Erase::Pseudonymise,
                    ),
                    Link::Row,
                ),
            ),
        ],
    )?
    .with_primary_key(&["id"])
}

fn temp_dir(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(scoped_db_name(label));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("the temp directory is created");
    dir
}

// [spec:pgorm:req:personal.access-record/test]    `access_record_file` opens with `-- pgorm: personal-data-audit <digest>` over the SHA-256 of its body, grants column-level SELECT/INSERT/UPDATE and table-level DELETE on personal and classified tables (leaving unclassified tables out), grants the layer's records tables, revokes stale grants in a DO block, and closes with the server configuration comment; missing `access_record` returns `NoAccessRecord` and invalid role names are refused at `build`
#[test]
fn access_record_file_format_and_validation() -> Result<(), String> {
    struct Produced {
        forward: String,
        reversed: String,
        digest: Option<String>,
        plain_digest: Option<String>,
        plain_file: Result<String, PersonalError>,
        plain_check: Result<(), PersonalError>,
        bad_roles: Vec<bool>,
    }
    fn produce() -> Result<Produced, String> {
        let forward = audited_inventory(school_with_plain(), "pgorm_audit");
        let mut reversed_tables = school_with_plain();
        reversed_tables.reverse();
        let reversed = audited_inventory(reversed_tables, "pgorm_audit");

        let file = forward
            .access_record_file("m20261221_000002_audit")
            .map_err(|err| err.to_string())?;
        let reversed_file = reversed
            .access_record_file("m20261221_000002_audit")
            .map_err(|err| err.to_string())?;

        let plain: Inventory = Inventory::new()
            .functions(FunctionSecurity::Invoker)
            .evidence(Period::Years(3), HoldDef::new("consent_records"))
            .build()
            .map_err(|err| err.to_string())?;

        let long_role = "r".repeat(64);
        let bad_roles = ["", long_role.as_str(), "bad\0role"]
            .into_iter()
            .map(|bad| {
                let built: Result<Inventory, Error> = Inventory::new()
                    .functions(FunctionSecurity::Invoker)
                    .evidence(Period::Years(3), HoldDef::new("consent_records"))
                    .access_record(bad)
                    .build();
                matches!(built, Err(Error::Personal(PersonalError::Declaration(_))))
            })
            .collect();

        Ok(Produced {
            forward: file.text().to_owned(),
            reversed: reversed_file.text().to_owned(),
            digest: forward.access_record_digest(),
            plain_digest: plain.access_record_digest(),
            plain_file: plain
                .access_record_file("m1")
                .map(|file| file.text().to_owned()),
            plain_check: plain.check_frozen_access_record(Path::new("/nonexistent")),
            bad_roles,
        })
    }
    fn verify_format(produced: Result<Produced, String>) -> Result<(), String> {
        let Produced {
            forward,
            reversed,
            digest,
            plain_digest,
            plain_file,
            plain_check,
            bad_roles,
        } = produced?;

        same("table order independence", forward.clone(), reversed)?;
        let (first, body) = forward
            .split_once('\n')
            .ok_or_else(|| "the file has no opening line".to_owned())?;
        let expected_digest: String = Sha256::digest(body.as_bytes())
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        same(
            "the opening line",
            first.to_owned(),
            format!("{PERSONAL_DATA_AUDIT_LINE}{expected_digest}"),
        )?;
        same("access_record_digest", digest, Some(expected_digest))?;

        for expected in [
            "GRANT SELECT (\"token\"), INSERT (\"token\"), UPDATE (\"token\") ON \
             \"public\".\"api_token\" TO \"pgorm_audit\";",
            "GRANT DELETE ON \"public\".\"api_token\" TO \"pgorm_audit\";",
            "GRANT SELECT (\"name\", \"email\"), INSERT (\"name\", \"email\"), UPDATE (\"name\", \
             \"email\") ON \"public\".\"educator\" TO \"pgorm_audit\";",
            "GRANT DELETE ON \"public\".\"educator\" TO \"pgorm_audit\";",
            "GRANT SELECT, INSERT, UPDATE ON \"pgorm_personal\".\"choices_educator\" TO \
             \"pgorm_audit\";",
            "GRANT DELETE ON \"pgorm_personal\".\"choices_educator\" TO \"pgorm_audit\";",
            "GRANT SELECT, INSERT, UPDATE ON \"pgorm_personal\".\"disclosed_educator\" TO \
             \"pgorm_audit\";",
            "GRANT DELETE ON \"pgorm_personal\".\"disclosed_educator\" TO \"pgorm_audit\";",
            "GRANT SELECT, INSERT, UPDATE ON \"pgorm_personal\".\"choices_student\" TO \
             \"pgorm_audit\";",
            "GRANT SELECT, INSERT, UPDATE ON \"pgorm_personal\".\"disclosed_student\" TO \
             \"pgorm_audit\";",
            "REVOKE SELECT, INSERT, UPDATE, DELETE ON TABLE %I.%I FROM %I",
            "REVOKE SELECT (%I), INSERT (%I), UPDATE (%I) ON TABLE %I.%I FROM %I",
            "shared_preload_libraries",
            "CREATE EXTENSION pgaudit",
            "NOLOGIN",
            "pgaudit.role",
            "pgaudit.log_parameter",
            "TRUNCATE",
            "write",
        ] {
            if !forward.contains(expected) {
                return Err(format!(
                    "missing `{expected}` in access record file:\n{forward}"
                ));
            }
        }
        if forward.contains("plain_log") {
            return Err("unclassified table `plain_log` must not appear in grants".to_owned());
        }
        same("plain digest", plain_digest, None)?;
        same(
            "plain access_record_file",
            plain_file,
            Err(PersonalError::NoAccessRecord),
        )?;
        same(
            "plain check_frozen_access_record",
            plain_check,
            Err(PersonalError::NoAccessRecord),
        )?;
        same("bad role names refused", bad_roles, vec![true; 3])
    }
    verify_format(produce())
}

// [spec:pgorm:req:personal.access-record/test]    `check_frozen_access_record` holds the last `.sql` file opening with `-- pgorm: personal-data-audit ` to the current access-record text, passing over layer and plain migrations, refusing missing, drifted and edited files with `PersonalError::Drift`, and unreadable directories with `PersonalError::Unreadable`
#[test]
fn check_frozen_access_record_detects_drift() -> Result<(), String> {
    fn answers() -> Result<Vec<String>, String> {
        let dir = temp_dir("personal_access_record_drift");
        let io = |err: std::io::Error| err.to_string();
        let audit_a = audited_inventory(school(), "pgorm_audit_a");
        let audit_b = audited_inventory(school(), "pgorm_audit_b");

        let check = |inv: &Inventory, path: &Path| match inv.check_frozen_access_record(path) {
            Ok(()) => "frozen".to_owned(),
            Err(PersonalError::Drift {
                from: LayerSource::File(file),
                frozen,
                current,
            }) => format!(
                "drift {file:?} {} {}",
                frozen.map_or("none", |d| if d == current { "same" } else { "other" }),
                if Some(current) == inv.access_record_digest() {
                    "current"
                } else {
                    "stale"
                }
            ),
            Err(PersonalError::Unreadable { .. }) => "unreadable".to_owned(),
            Err(other) => format!("{other}"),
        };

        let mut answers = vec![check(&audit_a, &dir)];
        MigrationFile::new("m20260101_000000_schema", ["SELECT 1"])
            .freeze(&dir)
            .map_err(io)?;
        audit_a
            .migration_file("m20260101_000001_personal_data")
            .freeze(&dir)
            .map_err(io)?;
        answers.push(check(&audit_a, &dir));

        audit_a
            .access_record_file("m20260101_000002_audit")
            .map_err(|err| err.to_string())?
            .freeze(&dir)
            .map_err(io)?;
        answers.push(check(&audit_a, &dir));
        answers.push(check(&audit_b, &dir));

        audit_b
            .access_record_file("m20260101_000003_audit")
            .map_err(|err| err.to_string())?
            .freeze(&dir)
            .map_err(io)?;
        answers.push(check(&audit_b, &dir));
        answers.push(check(&audit_a, &dir));

        let last = dir.join("m20260101_000003_audit.sql");
        let edited = std::fs::read_to_string(&last)
            .map_err(io)?
            .replace("TRUNCATE", "TRUNCATE (edited)");
        std::fs::write(&last, edited).map_err(io)?;
        answers.push(check(&audit_b, &dir));

        std::fs::remove_dir_all(&dir).map_err(io)?;
        answers.push(check(&audit_a, &dir));
        Ok(answers)
    }
    fn holds_the_last(answers: Result<Vec<String>, String>) -> Result<(), String> {
        same(
            "drift answers",
            answers?,
            vec![
                "drift None none current".to_owned(),
                "drift None none current".to_owned(),
                "frozen".to_owned(),
                "drift Some(\"m20260101_000002_audit.sql\") other current".to_owned(),
                "frozen".to_owned(),
                "drift Some(\"m20260101_000003_audit.sql\") other current".to_owned(),
                "drift Some(\"m20260101_000003_audit.sql\") same current".to_owned(),
                "unreadable".to_owned(),
            ],
        )
    }
    holds_the_last(answers())
}

/// Drop a test role cleanly after dropping all its database privileges.
async fn drop_role(db: &DatabaseConnection, role: &str) {
    let _ = db
        .batch_execute(&format!(
            "REASSIGN OWNED BY \"{role}\" TO CURRENT_USER; DROP OWNED BY \"{role}\"; DROP ROLE IF \
             EXISTS \"{role}\";"
        ))
        .await;
}

async fn column_privs(
    db: &DatabaseConnection,
    role: &str,
    table: &str,
    column: &str,
) -> Result<(bool, bool, bool), Error> {
    let row = db
        .query_one(
            "SELECT pg_catalog.has_column_privilege($1, $2, $3, 'SELECT'), \
             pg_catalog.has_column_privilege($1, $2, $3, 'INSERT'), \
             pg_catalog.has_column_privilege($1, $2, $3, 'UPDATE')",
            &[&role, &table, &column],
        )
        .await?;
    Ok((row.get(0), row.get(1), row.get(2)))
}

async fn table_privs(
    db: &DatabaseConnection,
    role: &str,
    table: &str,
) -> Result<(bool, bool, bool, bool), Error> {
    let row = db
        .query_one(
            "SELECT pg_catalog.has_table_privilege($1, $2, 'SELECT'), \
             pg_catalog.has_table_privilege($1, $2, 'INSERT'), \
             pg_catalog.has_table_privilege($1, $2, 'UPDATE'), \
             pg_catalog.has_table_privilege($1, $2, 'DELETE')",
            &[&role, &table],
        )
        .await?;
    Ok((row.get(0), row.get(1), row.get(2), row.get(3)))
}

// [spec:pgorm:req:personal.access-record/test]    applying `access_record_file` grants the role SELECT/INSERT/UPDATE on exactly the classified/personal columns and DELETE on their tables, plus SELECT/INSERT/UPDATE/DELETE on the layer's records tables; applying a later file after removing a classified column, unclassifying a table or dropping a subject revokes the stale grants cleanly
#[pgorm_macros::test]
async fn access_record_grants_and_revokes_in_postgres() -> Result<(), String> {
    type ColPriv = (bool, bool, bool);
    type TblPriv = (bool, bool, bool, bool);
    struct Snapshot {
        before_cols: Vec<ColPriv>,
        before_tables: Vec<TblPriv>,
        before_records: Vec<TblPriv>,
        after_cols: Vec<ColPriv>,
        after_tables: Vec<TblPriv>,
        after_records: Vec<TblPriv>,
    }
    async fn apply(ctx: &TestContext) -> Result<Snapshot, String> {
        let role = scoped_db_name("pgorm_audit_role");
        let produced: Result<Snapshot, Error> = async {
            let db = ctx.db.get().await?;
            let tables = school_with_plain();
            let schema = Schema::new();
            for shape in &tables {
                db.batch_execute(&schema.create_table_from_shape(shape)?.to_string())
                    .await?;
            }
            let inv1 = audited_inventory(tables, &role);
            db.batch_execute(inv1.migration_file("m1").text()).await?;
            db.batch_execute(&format!("CREATE ROLE \"{role}\" NOLOGIN;"))
                .await?;

            let audit1 = inv1.access_record_file("m2_audit")?;
            db.batch_execute(audit1.text()).await?;
            db.batch_execute(audit1.text()).await?;

            let before_cols = vec![
                column_privs(&db, &role, "public.educator", "name").await?,
                column_privs(&db, &role, "public.educator", "email").await?,
                column_privs(&db, &role, "public.educator", "id").await?,
                column_privs(&db, &role, "public.api_token", "token").await?,
                column_privs(&db, &role, "public.api_token", "id").await?,
            ];
            let before_tables = vec![
                table_privs(&db, &role, "public.educator").await?,
                table_privs(&db, &role, "public.api_token").await?,
                table_privs(&db, &role, "public.plain_log").await?,
            ];
            let before_records = vec![
                table_privs(&db, &role, "pgorm_personal.choices_educator").await?,
                table_privs(&db, &role, "pgorm_personal.disclosed_educator").await?,
                table_privs(&db, &role, "pgorm_personal.choices_student").await?,
                table_privs(&db, &role, "pgorm_personal.disclosed_student").await?,
            ];

            let inv2 = audited_inventory(vec![shrunk_educator()?, plain_table("plain_log")], &role);
            let audit2 = inv2.access_record_file("m3_audit")?;
            db.batch_execute(audit2.text()).await?;

            let after_cols = vec![
                column_privs(&db, &role, "public.educator", "email").await?,
                column_privs(&db, &role, "public.educator", "name").await?,
                column_privs(&db, &role, "public.api_token", "token").await?,
            ];
            let after_tables = vec![
                table_privs(&db, &role, "public.educator").await?,
                table_privs(&db, &role, "public.api_token").await?,
            ];
            let after_records = vec![
                table_privs(&db, &role, "pgorm_personal.choices_educator").await?,
                table_privs(&db, &role, "pgorm_personal.choices_student").await?,
                table_privs(&db, &role, "pgorm_personal.disclosed_student").await?,
            ];

            drop_role(&db, &role).await;
            Ok(Snapshot {
                before_cols,
                before_tables,
                before_records,
                after_cols,
                after_tables,
                after_records,
            })
        }
        .await;
        produced.map_err(|err| err.to_string())
    }
    fn check(snapshot: Result<Snapshot, String>) -> Result<(), String> {
        let Snapshot {
            before_cols,
            before_tables,
            before_records,
            after_cols,
            after_tables,
            after_records,
        } = snapshot?;
        same(
            "initial column grants",
            before_cols,
            vec![
                (true, true, true),
                (true, true, true),
                (false, false, false),
                (true, true, true),
                (false, false, false),
            ],
        )?;
        same(
            "initial table grants",
            before_tables,
            vec![
                (false, false, false, true),
                (false, false, false, true),
                (false, false, false, false),
            ],
        )?;
        same(
            "initial records grants",
            before_records,
            vec![(true, true, true, true); 4],
        )?;
        same(
            "after revoke column grants",
            after_cols,
            vec![
                (true, true, true),
                (false, false, false),
                (false, false, false),
            ],
        )?;
        same(
            "after revoke table grants",
            after_tables,
            vec![(false, false, false, true), (false, false, false, false)],
        )?;
        same(
            "after revoke records grants",
            after_records,
            vec![
                (true, true, true, true),
                (false, false, false, false),
                (false, false, false, false),
            ],
        )
    }
    let ctx = TestContext::new("personal_access_record_grants").await;
    let produced = apply(&ctx).await;
    ctx.delete().await;
    check(produced)
}

// [spec:pgorm:req:personal.access-record/test]    `verify` reports pgAudit gaps only when `access_record(role)` is set: extension missing, `pgaudit.role` unset or set to another role, role missing or able to log in, and `pgaudit.log_parameter` enabled
#[pgorm_macros::test]
async fn verify_reports_pgaudit_gaps() -> Result<(), String> {
    struct Verified {
        role: String,
        plain: Vec<Gap>,
        initial: Vec<Gap>,
        misconfigured: Vec<Gap>,
        only_ext: Vec<Gap>,
    }
    async fn run(ctx: &TestContext) -> Result<Verified, String> {
        let role = scoped_db_name("pgorm_verify_audit");
        let produced: Result<Verified, Error> = async {
            let mut db = ctx.db.get().await?;
            let schema = Schema::new();
            for shape in &school() {
                db.batch_execute(&schema.create_table_from_shape(shape)?.to_string())
                    .await?;
            }
            let plain: Inventory = {
                let mut builder = Inventory::new();
                for shape in school() {
                    builder = builder.shape(shape);
                }
                builder
                    .functions(FunctionSecurity::Invoker)
                    .evidence(Period::Years(3), HoldDef::new("consent_records"))
                    .build()?
            };
            let audited = audited_inventory(school(), &role);
            db.batch_execute(plain.migration_file("m1").text()).await?;
            let plain_gaps = plain.verify(&db).await?;

            db.batch_execute(audited.migration_file("m2").text())
                .await?;
            let initial = audited.verify(&db).await?;

            db.batch_execute(&format!("CREATE ROLE \"{role}\" LOGIN;"))
                .await?;
            let misconfigured = db
                .transaction(async |tx| {
                    tx.batch_execute(
                        "SET LOCAL pgaudit.role = 'some_other_role'; SET LOCAL \
                         pgaudit.log_parameter = 'on';",
                    )
                    .await?;
                    audited.verify(&*tx).await
                })
                .await?;

            db.batch_execute(&format!("ALTER ROLE \"{role}\" NOLOGIN;"))
                .await?;
            let only_ext = db
                .transaction(async |tx| {
                    tx.batch_execute(&format!(
                        "SET LOCAL pgaudit.role = '{role}'; SET LOCAL pgaudit.log_parameter = \
                         'off';"
                    ))
                    .await?;
                    audited.verify(&*tx).await
                })
                .await?;

            drop_role(&db, &role).await;
            Ok(Verified {
                role,
                plain: plain_gaps,
                initial,
                misconfigured,
                only_ext,
            })
        }
        .await;
        produced.map_err(|err| err.to_string())
    }
    fn check(verified: Result<Verified, String>) -> Result<(), String> {
        let Verified {
            role,
            plain,
            initial,
            misconfigured,
            only_ext,
        } = verified?;
        same("inventory without access_record", plain, Vec::new())?;
        same(
            "unconfigured server",
            initial,
            vec![
                Gap::PgauditMissing { role: role.clone() },
                Gap::PgauditRole {
                    role: role.clone(),
                    found: None,
                },
                Gap::AccessRecordRoleMissing { role: role.clone() },
            ],
        )?;
        same(
            "misconfigured server",
            misconfigured,
            vec![
                Gap::PgauditMissing { role: role.clone() },
                Gap::PgauditRole {
                    role: role.clone(),
                    found: Some("some_other_role".to_owned()),
                },
                Gap::AccessRecordRoleCanLogin { role: role.clone() },
                Gap::PgauditLogParameter,
            ],
        )?;
        same(
            "only extension missing",
            only_ext,
            vec![Gap::PgauditMissing { role }],
        )
    }
    let ctx = TestContext::new("personal_access_record_verify").await;
    let produced = run(&ctx).await;
    ctx.delete().await;
    check(produced)
}

/// Disposable Docker container running PostgreSQL 19 with `pgaudit` preloaded
/// and `logging_collector = on` writing to `pg_log/audit.log`.
struct PgauditContainer {
    id: String,
    port: u16,
}

impl Drop for PgauditContainer {
    fn drop(&mut self) {
        let _ = Command::new("docker")
            .args(["rm", "-f", &self.id])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

impl PgauditContainer {
    fn ensure_image() -> Result<(), String> {
        let has_image = Command::new("docker")
            .args(["image", "inspect", "pgorm-test-pgaudit:19"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map_err(|err| format!("failed to run docker: {err}"))?
            .success();
        if has_image {
            return Ok(());
        }
        let mut child = Command::new("docker")
            .args(["build", "-t", "pgorm-test-pgaudit:19", "-"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|err| format!("failed to spawn docker build: {err}"))?;
        if let Some(mut stdin) = child.stdin.take() {
            stdin
                .write_all(
                    b"FROM postgres:19\nRUN apt-get update -qq && apt-get install -y \
                      --no-install-recommends postgresql-19-pgaudit && rm -rf \
                      /var/lib/apt/lists/*\n",
                )
                .map_err(|err| format!("failed to write Dockerfile: {err}"))?;
        }
        let output = child
            .wait_with_output()
            .map_err(|err| format!("docker build failed: {err}"))?;
        if !output.status.success() {
            return Err(format!(
                "docker build pgorm-test-pgaudit:19 failed: {}",
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        Ok(())
    }

    async fn start() -> Result<Self, String> {
        Self::ensure_image()?;
        let name = scoped_db_name("pgorm_pgaudit");
        let output = Command::new("docker")
            .args([
                "run",
                "-d",
                "--rm",
                "--name",
                &name,
                "-p",
                "127.0.0.1:0:5432",
                "-e",
                "POSTGRES_HOST_AUTH_METHOD=trust",
                "pgorm-test-pgaudit:19",
                "-c",
                "shared_preload_libraries=pgaudit",
                "-c",
                "logging_collector=on",
                "-c",
                "log_directory=pg_log",
                "-c",
                "log_filename=audit.log",
                "-c",
                "pgaudit.log=none",
                "-c",
                "pgaudit.log_parameter=off",
            ])
            .output()
            .map_err(|err| format!("failed to start pgaudit container: {err}"))?;
        if !output.status.success() {
            return Err(format!(
                "docker run failed: {}",
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        let id = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        let port_out = Command::new("docker")
            .args(["port", &id, "5432/tcp"])
            .output()
            .map_err(|err| format!("docker port failed: {err}"))?;
        let port_str = String::from_utf8_lossy(&port_out.stdout);
        let port: u16 = port_str
            .lines()
            .next()
            .and_then(|line| line.rsplit(':').next())
            .and_then(|p| p.trim().parse().ok())
            .ok_or_else(|| format!("could not parse mapped port from `{port_str}`"))?;
        let container = Self { id, port };

        let deadline = Instant::now() + Duration::from_secs(30);
        let mut config = Config::new();
        config.host("127.0.0.1");
        config.port(port);
        config.user("postgres");
        config.dbname("postgres");
        loop {
            let pool = connect(config.clone());
            if let Ok(conn) = pool.get().await
                && conn.query_one("SELECT 1", &[]).await.is_ok()
            {
                return Ok(container);
            }
            if Instant::now() > deadline {
                return Err("timed out waiting for pgaudit postgres container".to_owned());
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }

    fn config(&self) -> Config {
        let mut config = Config::new();
        config.host("127.0.0.1");
        config.port(self.port);
        config.user("postgres");
        config.dbname("postgres");
        config
    }
}

/// Read all `AUDIT:` lines written to `pg_log/audit.log` after byte offset
/// `from`, returning `(new_offset, audit_lines)`.
async fn read_audit_lines(
    db: &DatabaseConnection,
    from: usize,
) -> Result<(usize, Vec<String>), Error> {
    tokio::time::sleep(Duration::from_millis(50)).await;
    let content: String = db
        .query_one("SELECT pg_catalog.pg_read_file('pg_log/audit.log')", &[])
        .await?
        .get(0);
    let tail = content.get(from..).unwrap_or("");
    let lines = tail
        .lines()
        .filter(|line| line.contains("AUDIT:"))
        .map(str::to_owned)
        .collect();
    Ok((content.len(), lines))
}

// [spec:pgorm:req:personal.access-record/test]    live PostgreSQL 19 + pgAudit: `verify` returns empty when properly configured, SELECT/INSERT/UPDATE/DELETE touching classified or personal columns are recorded, table-form COPY to and from such a column is recorded as COPY, statements touching none of them are not recorded, calls to generated layer functions are recorded by the statements inside them, bound parameter values never appear in the audit log, and revoking a column stops auditing it
#[pgorm_macros::test]
async fn live_pgaudit_records_classified_access() -> Result<(), String> {
    struct LiveAudit {
        clean_gaps: Vec<Gap>,
        param_gap: Vec<Gap>,
        unclassified_lines: Vec<String>,
        dml_lines: Vec<String>,
        copy_lines: Vec<String>,
        delete_lines: Vec<String>,
        export_lines: Vec<String>,
        erase_lines: Vec<String>,
        revoked_lines: Vec<String>,
        remaining_lines: Vec<String>,
        exported_tables: usize,
        erased_updated: u64,
        copied_nonempty: bool,
    }
    async fn run() -> Result<LiveAudit, String> {
        let container = PgauditContainer::start().await?;
        let pool = connect(container.config());
        let role = "pgorm_audit";

        let produced: Result<LiveAudit, Error> = async {
            let mut db = pool.get().await?;
            let tables = school_with_plain();
            let schema = Schema::new();
            for shape in &tables {
                db.batch_execute(&schema.create_table_from_shape(shape)?.to_string())
                    .await?;
            }

            let inventory = audited_inventory(tables, role);
            db.batch_execute(inventory.migration_file("m1").text())
                .await?;
            db.batch_execute(&format!(
                "CREATE EXTENSION pgaudit;\n\
                 CREATE ROLE \"{role}\" NOLOGIN;\n\
                 ALTER DATABASE postgres SET pgaudit.role = '{role}';\n\
                 SET pgaudit.role = '{role}';"
            ))
            .await?;
            db.batch_execute(inventory.access_record_file("m2_audit")?.text())
                .await?;

            let clean_gaps = inventory.verify(&db).await?;
            let param_gap = db
                .transaction(async |tx| {
                    tx.batch_execute("SET LOCAL pgaudit.log_parameter = 'on';")
                        .await?;
                    inventory.verify(&*tx).await
                })
                .await?;

            let (mut offset, _) = read_audit_lines(&db, 0).await?;

            db.execute(
                "INSERT INTO plain_log (id, note) VALUES ($1, $2)",
                &[&1_i32, &"unclassified-note"],
            )
            .await?;
            let _ = db
                .query_all("SELECT id, note FROM plain_log WHERE id = $1", &[&1_i32])
                .await?;
            db.execute(
                "UPDATE plain_log SET note = $1 WHERE id = $2",
                &[&"updated-plain", &1_i32],
            )
            .await?;
            db.execute("DELETE FROM plain_log WHERE id = $1", &[&1_i32])
                .await?;
            db.execute("INSERT INTO educator (id) VALUES ($1)", &[&100_i64])
                .await?;
            let _ = db
                .query_all("SELECT id FROM educator WHERE id = $1", &[&100_i64])
                .await?;
            db.execute("UPDATE educator SET id = id WHERE id = $1", &[&100_i64])
                .await?;

            let plain_copy_out = CopyToStatement::new(Name::runtime("plain_log"), CopyText);
            let _: Vec<Bytes> = db.copy_out(&plain_copy_out).await?.try_collect().await?;
            let id_copy_out = CopyToStatement::new(
                Query::select()
                    .column(Name::runtime("id"))
                    .from(Name::runtime("educator"))
                    .take(),
                CopyText,
            );
            let _: Vec<Bytes> = db.copy_out(&id_copy_out).await?.try_collect().await?;
            let mut id_copy_in = CopyFromStatement::new(Name::runtime("educator"), CopyText);
            id_copy_in.columns([Name::runtime("id")]);
            let mut sink = db.copy_in(&id_copy_in).await?;
            sink.send(Bytes::from_static(b"101\n")).await?;
            sink.finish().await?;

            let (next, unclassified_lines) = read_audit_lines(&db, offset).await?;
            offset = next;

            db.execute(
                "INSERT INTO educator (id, name, email) VALUES ($1, $2, $3)",
                &[
                    &1_i64,
                    &"SentinelNameInsert991",
                    &"sentinel_insert_991@example.com",
                ],
            )
            .await?;
            let _ = db
                .query_one(
                    "SELECT name FROM educator WHERE email = $1",
                    &[&"sentinel_insert_991@example.com"],
                )
                .await?;
            db.execute(
                "UPDATE educator SET name = $1 WHERE id = $2",
                &[&"SentinelNameUpdate992", &1_i64],
            )
            .await?;
            db.execute(
                "INSERT INTO api_token (id, educator_id, token) VALUES ($1, $2, $3)",
                &[&1_i32, &1_i64, &"tok_sentinel_classified_993"],
            )
            .await?;
            let _ = db
                .query_one("SELECT token FROM api_token WHERE id = $1", &[&1_i32])
                .await?;

            let (next, dml_lines) = read_audit_lines(&db, offset).await?;
            offset = next;

            let mut classified_copy_in =
                CopyFromStatement::new(Name::runtime("educator"), CopyText);
            classified_copy_in.columns([Name::runtime("id"), Name::runtime("name")]);
            let mut sink = db.copy_in(&classified_copy_in).await?;
            sink.send(Bytes::from_static(b"2\tCopiedSentinel994\n"))
                .await?;
            sink.finish().await?;

            let classified_copy_out = CopyToStatement::new(Name::runtime("educator"), CopyText);
            let copied_bytes: Vec<Bytes> = db
                .copy_out(&classified_copy_out)
                .await?
                .try_collect()
                .await?;
            let copied_nonempty = !copied_bytes.is_empty();

            let (next, copy_lines) = read_audit_lines(&db, offset).await?;
            offset = next;

            db.execute("DELETE FROM educator WHERE id = $1", &[&101_i64])
                .await?;
            let (next, delete_lines) = read_audit_lines(&db, offset).await?;
            offset = next;

            let ada = SubjectValue::new("educator", 1_i64);
            let exported = inventory.export(&db, &ada).await?;
            let exported_tables = exported.tables.len();
            let (next, export_lines) = read_audit_lines(&db, offset).await?;
            offset = next;

            let key = PseudonymKey::new(*b"pgaudit-live-test-32-byte-secret")?;
            let erased = inventory.key(&key).erase(&db, &ada).await?;
            let erased_updated = erased.tables[0].updated;
            let (next, erase_lines) = read_audit_lines(&db, offset).await?;
            offset = next;

            let shrunk = audited_inventory(vec![shrunk_educator()?], role);
            db.batch_execute(shrunk.access_record_file("m3_audit")?.text())
                .await?;
            let (next, _) = read_audit_lines(&db, offset).await?;
            offset = next;

            let _ = db
                .query_all("SELECT name FROM educator WHERE id = $1", &[&2_i64])
                .await?;
            let (next, revoked_lines) = read_audit_lines(&db, offset).await?;
            offset = next;

            let _ = db
                .query_all("SELECT email FROM educator WHERE id = $1", &[&2_i64])
                .await?;
            let (_, remaining_lines) = read_audit_lines(&db, offset).await?;

            Ok(LiveAudit {
                clean_gaps,
                param_gap,
                unclassified_lines,
                dml_lines,
                copy_lines,
                delete_lines,
                export_lines,
                erase_lines,
                revoked_lines,
                remaining_lines,
                exported_tables,
                erased_updated,
                copied_nonempty,
            })
        }
        .await;
        drop(pool);
        drop(container);
        produced.map_err(|err| err.to_string())
    }
    fn verify_live(live: Result<LiveAudit, String>) -> Result<(), String> {
        let LiveAudit {
            clean_gaps,
            param_gap,
            unclassified_lines,
            dml_lines,
            copy_lines,
            delete_lines,
            export_lines,
            erase_lines,
            revoked_lines,
            remaining_lines,
            exported_tables,
            erased_updated,
            copied_nonempty,
        } = live?;

        same("clean verify gaps", clean_gaps, Vec::new())?;
        same(
            "log_parameter gap",
            param_gap,
            vec![Gap::PgauditLogParameter],
        )?;
        same(
            "unclassified statements not logged",
            unclassified_lines,
            Vec::new(),
        )?;
        same("COPY TO returned rows", copied_nonempty, true)?;
        same("export returned educator table", exported_tables, 1)?;
        same("erase updated educator row", erased_updated, 1)?;

        let has = |lines: &[String], needle: &str| {
            lines
                .iter()
                .any(|line| line.contains("OBJECT,") && line.contains(needle))
        };
        for (label, lines, needle) in [
            (
                "INSERT on educator",
                &dml_lines,
                ",WRITE,INSERT,TABLE,public.educator,",
            ),
            (
                "SELECT on educator",
                &dml_lines,
                ",READ,SELECT,TABLE,public.educator,",
            ),
            (
                "UPDATE on educator",
                &dml_lines,
                ",WRITE,UPDATE,TABLE,public.educator,",
            ),
            (
                "INSERT on api_token",
                &dml_lines,
                ",WRITE,INSERT,TABLE,public.api_token,",
            ),
            (
                "SELECT on api_token",
                &dml_lines,
                ",READ,SELECT,TABLE,public.api_token,",
            ),
            (
                "COPY FROM educator",
                &copy_lines,
                ",WRITE,COPY,TABLE,public.educator,",
            ),
            (
                "COPY TO educator",
                &copy_lines,
                ",READ,COPY,TABLE,public.educator,",
            ),
            (
                "DELETE on educator",
                &delete_lines,
                ",WRITE,DELETE,TABLE,public.educator,",
            ),
            (
                "export SELECT educator",
                &export_lines,
                ",READ,SELECT,TABLE,public.educator,",
            ),
            (
                "export SELECT choices_educator",
                &export_lines,
                ",READ,SELECT,TABLE,pgorm_personal.choices_educator,",
            ),
            (
                "export SELECT disclosed_educator",
                &export_lines,
                ",READ,SELECT,TABLE,pgorm_personal.disclosed_educator,",
            ),
            (
                "erase UPDATE educator",
                &erase_lines,
                ",WRITE,UPDATE,TABLE,public.educator,",
            ),
            (
                "erase INSERT choices_educator",
                &erase_lines,
                ",WRITE,INSERT,TABLE,pgorm_personal.choices_educator,",
            ),
            (
                "still-classified email SELECT",
                &remaining_lines,
                ",READ,SELECT,TABLE,public.educator,",
            ),
        ] {
            if !has(lines, needle) {
                return Err(format!("missing `{label}` (`{needle}`) in {lines:#?}"));
            }
        }

        for sentinel in [
            "SentinelNameInsert991",
            "sentinel_insert_991@example.com",
            "SentinelNameUpdate992",
            "tok_sentinel_classified_993",
        ] {
            if dml_lines.iter().any(|line| line.contains(sentinel)) {
                return Err(format!(
                    "bound parameter `{sentinel}` leaked into audit log: {dml_lines:#?}"
                ));
            }
        }
        if !dml_lines.iter().all(|line| line.ends_with(",<not logged>")) {
            return Err(format!(
                "expected every DML audit line to end with `,<not logged>`: {dml_lines:#?}"
            ));
        }
        if copy_lines
            .iter()
            .any(|line| line.contains("CopiedSentinel994"))
        {
            return Err(format!(
                "COPY payload leaked into audit log: {copy_lines:#?}"
            ));
        }
        if erase_lines
            .iter()
            .any(|line| line.contains("pgaudit-live-test-32-byte-secret"))
        {
            return Err(format!(
                "pseudonym key leaked into audit log: {erase_lines:#?}"
            ));
        }
        same(
            "revoked column `name` not logged",
            revoked_lines,
            Vec::new(),
        )
    }
    verify_live(run().await)
}
