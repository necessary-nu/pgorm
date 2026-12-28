use super::*;

fn connection() -> turso_pg::PgConnection {
    let (_, database) = turso_pg::open_database(
        ":memory:",
        None,
        turso_pg::OpenFlags::default(),
        turso_pg::tursopg_database_opts(),
    )
    .unwrap();
    turso_pg::PgConnection::connect(&database).unwrap()
}

fn types(connection: &turso_pg::PgConnection, sql: &str, params: &[Type]) -> Vec<Type> {
    let oids: Vec<u32> = params.iter().map(Type::oid).collect();
    let statement = connection.prepare_with_types(sql, &oids).unwrap();
    let (columns, codecs) = describe_columns(&statement).unwrap();
    assert_eq!(columns.len(), codecs.len());
    columns.into_iter().map(|column| column.r#type).collect()
}

// [spec:pgorm:req:turso.rows/test]
#[test]
fn declared_types_do_not_depend_on_rows() {
    let connection = connection();
    connection.execute("CREATE TABLE typed(s smallint, i integer, b bigint, flag boolean, t text, v varchar(8), bytes bytea, r real)").unwrap();
    let expected = vec![
        Type::INT2,
        Type::INT4,
        Type::INT8,
        Type::BOOL,
        Type::TEXT,
        Type::VARCHAR,
        Type::BYTEA,
        Type::FLOAT4,
    ];
    assert_eq!(
        types(&connection, "SELECT * FROM typed WHERE false", &[]),
        expected
    );
    connection
        .execute("INSERT INTO typed DEFAULT VALUES")
        .unwrap();
    assert_eq!(types(&connection, "SELECT * FROM typed", &[]), expected);
}

#[test]
fn count_predicates_and_arithmetic_use_pg_typer() {
    let connection = connection();
    connection
        .execute("CREATE TABLE typed(i integer, flag boolean)")
        .unwrap();
    assert_eq!(
        types(
            &connection,
            "SELECT count(*) AS misleading, count(i), sum(i) FROM typed",
            &[]
        ),
        vec![Type::INT8, Type::INT8, Type::INT8],
    );
    assert_eq!(
        types(
            &connection,
            "SELECT EXISTS(SELECT 1 FROM typed), i=1, i IS NULL, NOT flag, flag AND true FROM typed",
            &[]
        ),
        vec![Type::BOOL, Type::BOOL, Type::BOOL, Type::BOOL, Type::BOOL],
    );
    assert_eq!(
        types(
            &connection,
            "SELECT 2147483648, 1 AS bool, $1 AS bigint, 1 + 2, i + 1, 1.25, NULL FROM typed",
            &[Type::BYTEA]
        ),
        vec![
            Type::INT8,
            Type::INT4,
            Type::BYTEA,
            Type::INT4,
            Type::INT4,
            Type::NUMERIC,
            Type::TEXT,
        ]
    );
}

#[test]
fn cast_and_rich_pg_types_preserve_exact_identities() {
    let connection = connection();
    assert_eq!(
        types(
            &connection,
            "SELECT NULL::smallint, NULL::varchar, NULL::bpchar, NULL::float4, NULL::float8, NULL::bytea, NULL::boolean, NULL::bigint",
            &[]
        ),
        vec![
            Type::INT2,
            Type::VARCHAR,
            Type::BPCHAR,
            Type::FLOAT4,
            Type::FLOAT8,
            Type::BYTEA,
            Type::BOOL,
            Type::INT8
        ],
    );
    connection
        .execute(
            "CREATE TABLE typed(c bpchar, a integer[], n numeric(18,4), u uuid, j json, jb jsonb, d date, ts timestamptz)",
        )
        .unwrap();
    assert_eq!(
        types(
            &connection,
            "SELECT c, a, n, u, j, jb, d, ts FROM typed WHERE false",
            &[]
        ),
        vec![
            Type::BPCHAR,
            Type::INT4_ARRAY,
            Type::NUMERIC,
            Type::UUID,
            Type::JSON,
            Type::JSONB,
            Type::DATE,
            Type::TIMESTAMPTZ,
        ]
    );
    assert_eq!(
        types(
            &connection,
            "SELECT NULL::uuid, NULL::json, NULL::jsonb, NULL::numeric",
            &[]
        ),
        vec![Type::UUID, Type::JSON, Type::JSONB, Type::NUMERIC]
    );
}

// [spec:pgorm:req:turso.rows/test]
// [spec:pgorm:req:turso.errors/test]
#[test]
fn unresolved_types_fail_before_consuming_rows() {
    let connection = connection();
    let statement = connection.prepare("SELECT ''::void").unwrap();
    let error = describe_columns(&statement).unwrap_err();
    assert!(error.code().is_none());
    assert!(error.to_string().contains("result column typing"));
}
