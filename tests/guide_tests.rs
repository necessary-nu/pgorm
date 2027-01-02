//! The user guide's shape: its chapter list, the modules that include the
//! chapters, and the examples in them.
//!
//! The examples themselves run as pgorm's doctests (`cargo test --doc -p
//! pgorm guide`); what is checked here is what a doctest run cannot see: that
//! no chapter is missing or out of order, that no example is skipped, and
//! that each chapter names the features it is there to teach.

use std::path::{Path, PathBuf};

use serde_json::Value;

/// The examples a doctest compiles but cannot run, per chapter, each with
/// the reason it cannot.
const NO_RUN: &[(&str, usize, &str)] = &[];

struct Chapter {
    id: String,
    title: String,
    file: String,
}

fn guide_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/guide")
}

fn chapters() -> Vec<Chapter> {
    let path = guide_dir().join("chapters.json");
    let text = std::fs::read_to_string(&path).expect("docs/guide/chapters.json is readable");
    let list: Value = serde_json::from_str(&text).expect("docs/guide/chapters.json is JSON");
    list["chapters"]
        .as_array()
        .expect("chapters.json holds a `chapters` array")
        .iter()
        .map(|chapter| {
            let field = |name: &str| {
                chapter[name]
                    .as_str()
                    .unwrap_or_else(|| panic!("a chapter has no string `{name}`: {chapter}"))
                    .to_owned()
            };
            Chapter {
                id: field("id"),
                title: field("title"),
                file: field("file"),
            }
        })
        .collect()
}

fn read_chapter(chapter: &Chapter) -> String {
    std::fs::read_to_string(guide_dir().join(&chapter.file)).unwrap_or_else(|err| {
        panic!(
            "chapter {} ({}) is unreadable: {err}",
            chapter.id, chapter.file
        )
    })
}

/// Each fenced block of a chapter: its info string and its lines.
fn fences(text: &str) -> Vec<(String, Vec<String>)> {
    let mut blocks = Vec::new();
    let mut open: Option<(String, Vec<String>)> = None;
    for line in text.lines() {
        let trimmed = line.trim_start();
        match open.take() {
            None => {
                if let Some(info) = trimmed.strip_prefix("```") {
                    open = Some((info.trim().to_owned(), Vec::new()));
                }
            }
            Some((info, mut lines)) => {
                if trimmed.starts_with("```") {
                    blocks.push((info, lines));
                } else {
                    lines.push(line.to_owned());
                    open = Some((info, lines));
                }
            }
        }
    }
    assert!(open.is_none(), "a fenced block is never closed");
    blocks
}

/// Whether rustdoc reads a block with this info string as Rust.
fn is_rust(info: &str) -> bool {
    const OTHER: &[&str] = &[
        "text",
        "sql",
        "toml",
        "sh",
        "console",
        "python",
        "javascript",
        "typescript",
        "json",
    ];
    info.split(',')
        .map(str::trim)
        .all(|word| !OTHER.contains(&word))
}

// [spec:pgorm:req:guide.chapters/test]    the list, the files, their titles and the modules agree
#[test]
fn chapter_list_matches_files_titles_and_modules() {
    let chapters = chapters();
    assert!(!chapters.is_empty(), "the guide lists no chapter");

    for chapter in &chapters {
        let text = read_chapter(chapter);
        let first = text.lines().next().unwrap_or_default();
        assert_eq!(
            first,
            format!("# {}", chapter.title),
            "chapter {} must open with its title",
            chapter.id
        );
        assert!(
            chapter
                .id
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'),
            "chapter id {} is not kebab-case",
            chapter.id
        );
    }

    let guide_rs =
        std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/guide.rs"))
            .expect("src/guide.rs is readable");
    let mut included = Vec::new();
    let mut pending: Option<String> = None;
    for line in guide_rs.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("#[doc = include_str!(\"../docs/guide/") {
            let file = rest
                .strip_suffix("\")]")
                .expect("an include names its file and closes");
            pending = Some(file.to_owned());
        } else if let Some(rest) = line.strip_prefix("pub mod ") {
            let module = rest.strip_suffix(" {}").expect("a chapter module is empty");
            let file = pending
                .take()
                .expect("every chapter module includes its chapter");
            included.push((module.to_owned(), file));
        }
    }
    let expected: Vec<(String, String)> = chapters
        .iter()
        .map(|chapter| (chapter.id.replace('-', "_"), chapter.file.clone()))
        .collect();
    assert_eq!(
        included, expected,
        "src/guide.rs includes the listed chapters in order"
    );

    let mut on_disk: Vec<String> = std::fs::read_dir(guide_dir())
        .expect("docs/guide is a directory")
        .map(|entry| {
            entry
                .expect("a directory entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .filter(|name| name.ends_with(".md") && name != "README.md")
        .collect();
    on_disk.sort();
    let mut listed: Vec<String> = chapters
        .iter()
        .map(|chapter| chapter.file.clone())
        .collect();
    listed.sort();
    assert_eq!(
        on_disk, listed,
        "every chapter file under docs/guide is listed, and no other"
    );

    let index = std::fs::read_to_string(guide_dir().join("README.md"))
        .expect("docs/guide/README.md is readable");
    let linked: Vec<String> = index
        .lines()
        .filter(|line| line.starts_with("| "))
        .filter_map(|line| {
            let target = line.split("](self::").nth(1)?;
            Some(target.split(')').next()?.to_owned())
        })
        .collect();
    assert_eq!(
        linked,
        expected
            .iter()
            .map(|(module, _)| module.clone())
            .collect::<Vec<_>>(),
        "the guide's index links every chapter, in order"
    );
}

// [spec:pgorm:req:guide.examples/test]    no example is skipped, each asserts, and each scratch database is dropped
#[test]
fn every_example_runs_and_asserts() {
    for chapter in chapters() {
        let text = read_chapter(&chapter);
        let mut no_run = 0;
        for (info, lines) in fences(&text) {
            if !is_rust(&info) {
                continue;
            }
            let words: Vec<&str> = info.split(',').map(str::trim).collect();
            assert!(
                !words.contains(&"ignore"),
                "chapter {} has an `ignore` example",
                chapter.id
            );
            assert!(
                !words.contains(&"should_panic"),
                "chapter {} has a `should_panic` example",
                chapter.id
            );
            if words.contains(&"no_run") {
                no_run += 1;
            }
            if words.contains(&"compile_fail") {
                continue;
            }
            let body = lines.join("\n");
            assert!(
                body.contains("assert"),
                "an example in chapter {} asserts nothing:\n{body}",
                chapter.id
            );
            if body.contains("Scratch::") {
                assert!(
                    body.contains(".finish().await"),
                    "an example in chapter {} never drops its scratch database:\n{body}",
                    chapter.id
                );
            }
        }
        let allowed = NO_RUN
            .iter()
            .find(|(id, _, _)| *id == chapter.id)
            .map_or(0, |(_, count, _)| *count);
        assert_eq!(
            no_run, allowed,
            "chapter {} has {no_run} `no_run` examples and NO_RUN allows {allowed}",
            chapter.id
        );
    }
}

/// What each chapter has to name, beyond the derives and the connection
/// methods the guide as a whole names: the features `guide.rust` gives that
/// chapter, each by the name a reader would look it up by.
const CHAPTER_NAMES: &[(&str, &[&str])] = &[
    (
        "getting-started",
        &["connect", "DatabasePool", "DatabaseConnection"],
    ),
    (
        "entities",
        &[
            "primary_key",
            "belongs_to",
            "has_many",
            "ActiveModelBehavior",
            "hooks",
            "Scope",
            "ScopeContext",
            "Every",
            "find_for",
            "join_for",
            "Insert::one_for",
            "ScopeOn",
            "disallowed-macros",
        ],
    ),
    (
        "writing",
        &[
            "set",
            "Insert::one",
            "Insert::many",
            "exec_returning_pk",
            "exec_returning_pks",
            "exec_returning_model",
            "exec_returning_models",
            "Update::one",
            "Update::many",
            "Delete::one",
            "Delete::many",
            "OnConflict",
            "MERGE",
        ],
    ),
    (
        "reading",
        &[
            "find",
            "filter",
            "into_tuple",
            "order_by_asc",
            "limit",
            "offset",
        ],
    ),
    ("pagination", &["paginate", "cursor_by", "stream"]),
    ("relations", &["Related", "load_one", "load_many", "graph"]),
    (
        "transactions",
        &[
            "transaction",
            "transaction_with",
            "transaction_with_retry",
            "RollbackFailed",
            "read_only_transaction",
            "snapshot",
            "ConnectionMut",
            "connect_read_only",
            "ReadOnlyPool",
            "unchecked",
            "read_only_refusal",
        ],
    ),
    ("errors", &["SqlError", "sql_error"]),
    ("raw-sql", &["sql!", "prql!"]),
    (
        "query-builder",
        &[
            "Query::select",
            "Query::insert",
            "Query::update",
            "Query::delete",
        ],
    ),
    ("pipeline", &["pipeline"]),
    (
        "values",
        &[
            "Decimal",
            "Json",
            "Range",
            "Multirange",
            "CreatedRange",
            "Interval",
            "money",
        ],
    ),
    (
        "schema",
        &[
            "create_table_from_entity",
            "create_enum_from_entity",
            "create_index_from_entity",
            "create_comments_from_entity",
        ],
    ),
    ("disjoint", &["Disjoint", "create_disjoint"]),
    ("one-of", &["OneOf", "create_one_of"]),
    (
        "copy",
        &["copy_in", "copy_out", "copy_in_rows", "copy_out_rows"],
    ),
    ("listen-notify", &["listener", "notify"]),
    (
        "statement-caches",
        &["clear_statement_caches", "statement_cache_channel"],
    ),
    ("configuration", &["connect_with", "ManagerConfig"]),
    ("metrics", &["InstrumentedPool", "MetricsCollector"]),
    ("migrations", &["Migrator", "Migration"]),
    ("codegen", &["entities_from_sql"]),
    ("postgres-releases", &["PostgreSQL 19", "check_sql"]),
    ("bindings", &["Python", "JavaScript"]),
    (
        "personal-data",
        &[
            "Subject",
            "Recipient",
            "Activity",
            "Hold",
            "Classification",
            "PersonalData",
            "ClassifiedData",
            "of = any",
            "of = all",
            "retain_from",
            "no_personal_data",
            "Inventory",
            "FunctionSecurity",
            "completeness",
            "migration_file",
            "check_frozen",
            "anonymizer_file",
            "check_frozen_anonymizer",
            "verify",
            "export",
            "erase",
            "export_for",
            "erase_for",
            "opt_out",
            "opt_in",
            "opt_out_for",
            "opt_in_for",
            "choice",
            "ChoiceReport",
            "Ungated",
            "Disclosure",
            "disclose",
            "disclose_for",
            "recipients",
            "recipients_for",
            "PseudonymKey",
            "Customer",
            "processor_report",
            "export_scope",
            "dispose_scope",
            "sweep",
            "sweep_for",
            "SweepReport",
            "report",
            "InventoryReport",
            "access_record",
            "access_record_file",
            "check_frozen_access_record",
            "<personal>",
            "<classified>",
        ],
    ),
    (
        "n-plus-one",
        &[
            "QueryBudget",
            "BudgetedConnection",
            "NPlusOneDetector",
            "find_by_ids",
            "load_linked",
            "load_many_paired",
            "limit_per_parent",
            "offset_per_parent",
            "SelectTree",
            "LateralJson",
            "BatchLoader",
            "ReadBatch",
            "pipeline_reads",
        ],
    ),
    (
        "query-ergonomics",
        &[
            "join_for",
            "eq_any",
            "filter_agg",
            "distinct_on",
            "exists",
            "loop_step",
            "lock_with",
            "exec_returning_model",
            "exec_returning_models",
            "inner_join_entity_for",
            "ts_headline",
            "setweight",
            "similarity",
        ],
    ),
    (
        "db-functions",
        &[
            "#[pgorm::function]",
            "db_fn!",
            "functions_from_sql",
            "Redacted",
            "call_for",
            "call_function",
        ],
    ),
];

/// The names a comma-separated `{ .. }` list holds, from the line in `source`
/// that opens with `opening`.
fn braced_names(source: &str, opening: &str) -> Vec<String> {
    let start = source
        .find(opening)
        .unwrap_or_else(|| panic!("`{opening}` is not in the source"));
    let rest = &source[start + opening.len()..];
    let end = rest.find('}').expect("the list closes");
    rest[..end]
        .split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .collect()
}

/// The name of the `async fn` a line of source declares, if it declares one.
fn async_method(line: &str) -> Option<String> {
    let rest = line.trim().strip_prefix("async fn ")?;
    Some(
        rest.chars()
            .take_while(|c| c.is_alphanumeric() || *c == '_')
            .collect(),
    )
}

/// The methods `src/database/connection.rs` declares for a caller to call:
/// every `async fn` but those a trait declares `#[doc(hidden)]`, the hooks a
/// connection implements a public method through.
fn connection_methods(connection: &str) -> Vec<String> {
    let mut hidden = Vec::new();
    let mut after_hidden = false;
    for line in connection.lines().map(str::trim) {
        if after_hidden && let Some(method) = async_method(line) {
            hidden.push(method);
        }
        after_hidden = line == "#[doc(hidden)]";
    }
    let mut methods: Vec<String> = connection
        .lines()
        .filter_map(async_method)
        .filter(|method| !hidden.contains(method))
        .collect();
    methods.dedup();
    methods.sort();
    methods.dedup();
    methods
}

// [spec:pgorm:req:scope.raw+2/test]    the clippy configuration the guide gives bans both raw-SQL macros and every
// method taking SQL text, each by its path from pgorm's root, the trait declaring it
// named, and no hidden method a connection implements it through
#[test]
fn clippy_configuration_bans_every_raw_text_entry() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let entities = read_chapter(
        &chapters()
            .into_iter()
            .find(|chapter| chapter.id == "entities")
            .expect("the entities chapter is listed"),
    );
    let connection = std::fs::read_to_string(root.join("src/database/connection.rs"))
        .expect("src/database/connection.rs is readable");
    let mut owner = None;
    let mut declared = Vec::new();
    let lines: Vec<&str> = connection.lines().map(str::trim).collect();
    for (idx, line) in lines.iter().enumerate() {
        if let Some(name) = line.strip_prefix("pub trait ") {
            owner = name
                .split(|c: char| !(c.is_alphanumeric() || c == '_'))
                .next()
                .map(str::to_owned);
        } else if line.starts_with("impl") {
            owner = None;
        }
        if let (Some(owner), Some(method)) = (&owner, async_method(line)) {
            let mut signature = String::new();
            for sig_line in &lines[idx..] {
                signature.push_str(sig_line);
                signature.push(' ');
                if sig_line.contains(';') || sig_line.contains('{') {
                    break;
                }
            }
            if signature.contains("SqlText") || signature.contains("sql: &str") {
                declared.push((owner.clone(), method));
            }
        }
    }
    let public = connection_methods(&connection);
    let methods: Vec<String> = declared
        .into_iter()
        .filter(|(_, method)| public.contains(method))
        .map(|(owner, method)| format!("pgorm::{owner}::{method}"))
        .collect();
    let others = [
        "pgorm::sql",
        "pgorm::prql",
        "pgorm::SelectorRaw::from_statement",
        "pgorm::SelectorRaw::into_tuple",
        "pgorm::SelectorRaw::with_columns",
        "pgorm::Select::from_raw_sql",
        "pgorm::FromQueryResult::find_by_statement",
    ];
    for path in methods.into_iter().chain(others.map(str::to_owned)) {
        assert!(
            entities.contains(&format!("path = \"{path}\"")),
            "the guide's clippy configuration does not ban `{path}`"
        );
    }
}

// [spec:pgorm:req:guide.rust+1/test]    every derive, every connection method and each chapter's features are named
#[test]
fn guide_names_every_feature() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let chapters = chapters();
    let text: Vec<(String, String)> = chapters
        .iter()
        .map(|chapter| (chapter.id.clone(), read_chapter(chapter)))
        .collect();
    let whole: String = text.iter().map(|(_, body)| body.as_str()).collect();

    let lib = std::fs::read_to_string(root.join("src/lib.rs")).expect("src/lib.rs is readable");
    let mut derives = braced_names(&lib, "pub use pgorm_macros::{");
    derives.extend([
        "SqlName".to_owned(),
        "StaticName".to_owned(),
        "MigrationName".to_owned(),
    ]);
    for derive in derives {
        assert!(
            whole.contains(&format!("`{derive}`")) || whole.contains(&format!("derive({derive})")),
            "the guide never names the `{derive}` derive"
        );
    }

    let connection = std::fs::read_to_string(root.join("src/database/connection.rs"))
        .expect("src/database/connection.rs is readable");
    for method in connection_methods(&connection) {
        assert!(
            whole.contains(&method),
            "the guide never names Connection::{method}"
        );
    }

    for (id, names) in CHAPTER_NAMES {
        let (_, body) = text
            .iter()
            .find(|(chapter, _)| chapter == id)
            .unwrap_or_else(|| panic!("CHAPTER_NAMES lists {id}, which chapters.json does not"));
        for name in *names {
            assert!(body.contains(name), "chapter {id} never names {name}");
        }
    }
    assert_eq!(
        CHAPTER_NAMES.len(),
        chapters.len(),
        "every chapter has its names listed"
    );
}

/// The texts that describe pgorm's personal-data support: the Rust guide's
/// chapter and its dialects, the specification's chapters, and the
/// personal module's API reference.
fn personal_texts(root: &Path) -> Vec<(PathBuf, String)> {
    let mut paths = vec![
        root.join("docs/guide/25-personal-data.md"),
        root.join("pgorm-python/guide/29-personal-data.md"),
        root.join("pgorm-napi/guide/29-personal-data.md"),
    ];
    let mut dirs = vec![root.join("src/personal")];
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(&dir).expect("src/personal is readable") {
            let path = entry.expect("a directory entry").path();
            match path.is_dir() {
                true => dirs.push(path),
                false => paths.push(path),
            }
        }
    }
    for entry in std::fs::read_dir(root.join("docs/spec")).expect("docs/spec is readable") {
        let path = entry.expect("a directory entry").path();
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned());
        if name.is_some_and(|name| name.starts_with("personal")) {
            paths.push(path);
        }
    }
    paths
        .into_iter()
        .map(|path| {
            let text = std::fs::read_to_string(&path)
                .unwrap_or_else(|err| panic!("{} is unreadable: {err}", path.display()));
            (path, text)
        })
        .collect()
}

/// Each sentence of `text` speaking of compliance that does not deny it.
fn compliance_claims(text: &str) -> Vec<String> {
    let flat: String = text
        .lines()
        .map(|line| line.trim_start_matches(['/', '!', '>', '#', ' ']))
        .collect::<Vec<_>>()
        .join(" ");
    flat.split(". ")
        .filter(|sentence| sentence.to_lowercase().contains("complian"))
        .filter(|sentence| {
            let lower = format!(" {} ", sentence.to_lowercase());
            ![" not ", " never ", " nothing ", " no "]
                .iter()
                .any(|denial| lower.contains(denial))
        })
        .map(str::to_owned)
        .collect()
}

// [spec:pgorm:def:personal.boundary/test]    the personal-data chapter names every law and standard pgorm does not make an application compliant with and each thing it leaves outside, and no chapter, specification chapter or API reference of personal data claims compliance
#[test]
fn personal_data_chapter_states_its_boundary() -> Result<(), String> {
    struct Boundary {
        chapter: String,
        claims: Vec<(PathBuf, String)>,
    }
    fn read() -> Boundary {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let texts = personal_texts(root);
        let chapter = texts
            .iter()
            .find(|(path, _)| path.ends_with("docs/guide/25-personal-data.md"))
            .map(|(_, text)| text.clone())
            .unwrap_or_default();
        let claims = texts
            .iter()
            .flat_map(|(path, text)| {
                compliance_claims(text)
                    .into_iter()
                    .map(|claim| (path.clone(), claim))
            })
            .collect();
        Boundary { chapter, claims }
    }
    fn stated(Boundary { chapter, claims }: Boundary) -> Result<(), String> {
        let named = [
            "the GDPR",
            "the UK GDPR",
            "the CCPA",
            "the Australian Privacy",
            "the Cyber Resilience Act",
            "the NIS2 Directive",
            "SOC 2",
            "ISO/IEC 27001",
            "ISO/IEC 27701",
            "## What stays outside pgorm",
            "backups and replicas",
            "`log_parameter_max_length`",
            "`log_parameter_max_length_on_error`",
            "caches, search indexes, analytics and warehouse copies",
            "files and objects the rows point to",
            "telling the recipients",
            "raw SQL and pgorm-query used directly",
            "row-level security",
            "a guardian",
            "identity checks and deadlines",
            "the organisation knows",
        ];
        if let Some(missing) = named.iter().find(|name| !chapter.contains(*name)) {
            return Err(format!("the personal-data chapter never names {missing}"));
        }
        match claims.first() {
            Some((path, claim)) => Err(format!("{} claims compliance: {claim}", path.display())),
            None => Ok(()),
        }
    }
    stated(read())
}

// [spec:pgorm:req:personal.guide/test]    the personal-data chapter is listed, its domain's layer is the one it freezes, it names the declarations, `of` with `any` and `all`, a clock and `no_personal_data`, the inventory, its function security, its context, completeness and verify, the frozen layer and the drift test, and export and erasure plain and under a context, each of those calls run by an example in a scratch database of the bakery's customers; and the Python and JavaScript chapters of the same id teach their binding's inventory
#[test]
fn personal_data_chapter_teaches_the_inventory() -> Result<(), String> {
    struct Taught {
        listed: bool,
        chapter: String,
        runnable: Vec<String>,
        dialects: Vec<(&'static str, String, &'static str)>,
        frozen: Result<(), String>,
    }
    fn read() -> Taught {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let listed = chapters()
            .iter()
            .any(|chapter| chapter.id == "personal-data");
        let chapter = std::fs::read_to_string(root.join("docs/guide/25-personal-data.md"))
            .unwrap_or_default();
        let runnable = fences(&chapter)
            .into_iter()
            .filter(|(info, _)| is_rust(info) && !info.contains("compile_fail"))
            .map(|(_, lines)| lines.join("\n"))
            .filter(|body| body.contains("Scratch::privacy"))
            .collect();
        let dialects = [
            (
                "pgorm-python/guide/29-personal-data.md",
                "pgorm.personal.Inventory",
            ),
            ("pgorm-napi/guide/29-personal-data.md", "personal.inventory"),
        ]
        .iter()
        .map(|(path, marker)| {
            (
                *path,
                std::fs::read_to_string(root.join(path)).unwrap_or_default(),
                *marker,
            )
        })
        .collect();
        let frozen = pgorm_guide_support::privacy::inventory()
            .check_frozen(root.join("docs/guide/privacy"))
            .map_err(|drift| drift.to_string());
        Taught {
            listed,
            chapter,
            runnable,
            dialects,
            frozen,
        }
    }
    fn teaches(
        Taught {
            listed,
            chapter,
            runnable,
            dialects,
            frozen,
        }: Taught,
    ) -> Result<(), String> {
        frozen?;
        if !listed {
            return Err("chapters.json lists no `personal-data` chapter".to_owned());
        }
        let named = [
            "ValueType, Subject)",
            "derive(Recipient)",
            "derive(Activity)",
            "gate = opt_in",
            "derive(Hold)",
            "Debug, Classification)",
            "derive(PersonalData)",
            "derive(ClassifiedData)",
            "of = any(",
            "of = all(",
            "retain_from",
            "no_personal_data",
            "FunctionSecurity::Definer",
            "Inventory::<(), BakeryId>",
            "completeness()",
            "migration_file(",
            "check_frozen(",
            "## What stays outside pgorm",
        ];
        if let Some(missing) = named.iter().find(|name| !chapter.contains(*name)) {
            return Err(format!("the personal-data chapter never shows {missing}"));
        }
        for call in [
            ".verify(",
            ".export(",
            ".erase(",
            ".opt_in(",
            ".opt_out(",
            ".disclose(",
            ".recipients(",
            ".export_for(",
            ".erase_for(",
            ".opt_in_for(",
            ".disclose_for(",
            ".recipients_for(",
            ".export_scope(",
            ".dispose_scope(",
            ".sweep(",
            ".sweep_for(",
        ] {
            if !runnable.iter().any(|body| body.contains(call)) {
                return Err(format!("no runnable example of the chapter calls {call}"));
            }
        }
        for (path, text, marker) in &dialects {
            if text.contains("has none of it yet") || !text.contains(marker) {
                return Err(format!(
                    "{path} does not teach its binding's personal-data inventory ({marker})"
                ));
            }
        }
        Ok(())
    }
    teaches(read())
}

struct GuideChapterSnapshot {
    id: &'static str,
    chapter_path: &'static str,
    listed: bool,
    chapter: String,
    runnable: Vec<String>,
    dialects: Vec<(&'static str, String, &'static [&'static str])>,
    turso: String,
    turso_matrix: String,
}

fn read_guide_snapshot(
    id: &'static str,
    chapter_path: &'static str,
    chapter: &'static str,
    dialects: &[(&'static str, &'static [&'static str])],
) -> GuideChapterSnapshot {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let listed = chapters().iter().any(|c| c.id == id);
    let runnable = fences(chapter)
        .into_iter()
        .filter(|(info, _)| is_rust(info) && !info.contains("compile_fail"))
        .map(|(_, lines)| lines.join("\n"))
        .collect();
    let dialects = dialects
        .iter()
        .map(|(path, markers)| {
            (
                *path,
                std::fs::read_to_string(root.join(path)).unwrap_or_default(),
                *markers,
            )
        })
        .collect();
    let turso = std::fs::read_to_string(root.join("docs/turso.md")).unwrap_or_default();
    let turso_matrix =
        std::fs::read_to_string(root.join("docs/turso-compatibility.md")).unwrap_or_default();
    GuideChapterSnapshot {
        id,
        chapter_path,
        listed,
        chapter: chapter.to_owned(),
        runnable,
        dialects,
        turso,
        turso_matrix,
    }
}

fn assert_guide_snapshot(
    snapshot: GuideChapterSnapshot,
    rust_markers: &[&str],
    turso_notes: &[&str],
) -> Result<(), String> {
    let GuideChapterSnapshot {
        id,
        chapter_path,
        listed,
        chapter,
        runnable,
        dialects,
        turso,
        turso_matrix,
    } = snapshot;
    if !listed {
        return Err(format!("chapters.json does not list {id}"));
    }
    for marker in rust_markers {
        if !chapter.contains(marker) {
            return Err(format!("{chapter_path} omits {marker}"));
        }
        if !runnable.iter().any(|body| body.contains(marker)) {
            return Err(format!(
                "no runnable example in {chapter_path} exercises {marker}"
            ));
        }
    }
    for (path, text, markers) in &dialects {
        for marker in *markers {
            if !text.contains(marker) {
                return Err(format!("{path} omits {marker}"));
            }
        }
    }
    for note in turso_notes {
        if !turso.contains(note) || !turso_matrix.contains(note) {
            return Err(format!("Turso docs omit {note}"));
        }
    }
    Ok(())
}

// [spec:pgorm:req:n-plus-one.documentation/test]    N+1 guide chapter exists across Rust, Python and JavaScript with runnable examples covering all six mitigations and updated Turso notes
#[test]
fn n_plus_one_chapter_covers_all_mitigations() -> Result<(), String> {
    fn read() -> GuideChapterSnapshot {
        read_guide_snapshot(
            "n-plus-one",
            "docs/guide/26-n-plus-one.md",
            pgorm_guide_support::n_plus_one_guide(),
            &[
                (
                    "pgorm-python/guide/30-n-plus-one.md",
                    &[
                        "QueryBudget",
                        "find_by_ids",
                        "limit_per_parent",
                        ".include(",
                        "lateral_json",
                        "BatchLoader",
                        ".batch(",
                    ],
                ),
                (
                    "pgorm-napi/guide/31-n-plus-one.md",
                    &[
                        "QueryBudget",
                        "findByIds",
                        "limitPerParent",
                        ".include(",
                        "lateral_json",
                        "BatchLoader",
                        ".batch(",
                    ],
                ),
            ],
        )
    }
    fn teaches(snapshot: GuideChapterSnapshot) -> Result<(), String> {
        assert_guide_snapshot(
            snapshot,
            &[
                "QueryBudget",
                "find_by_ids",
                "load_linked",
                "limit_per_parent",
                "SelectTree",
                "LateralJson",
                "BatchLoader",
                "pipeline_reads",
            ],
            &[
                "find_by_ids",
                "ReadBatch",
                "limit_per_parent",
                "LateralJson",
            ],
        )
    }
    teaches(read())
}

// [spec:pgorm:req:query-ergonomics.docs/test]
#[test]
fn query_ergonomics_guide_covers_all_additions() -> Result<(), String> {
    fn read() -> GuideChapterSnapshot {
        read_guide_snapshot(
            "query-ergonomics",
            "docs/guide/27-query-ergonomics.md",
            pgorm_guide_support::query_ergonomics_guide(),
            &[
                (
                    "pgorm-python/guide/31-query-ergonomics.md",
                    &[
                        "join_for",
                        "eq_any",
                        "filter_agg",
                        "distinct_on",
                        "exists",
                        "loop_step",
                        ".lock(",
                        "inner_join_entity",
                        "ts_headline",
                        "similarity",
                    ],
                ),
                (
                    "pgorm-napi/guide/32-query-ergonomics.md",
                    &[
                        "joinFor",
                        "eqAny",
                        "aggFilter",
                        "distinctOn",
                        "exists",
                        "loopStep",
                        ".lock(",
                        "innerJoinEntity",
                        "tsHeadline",
                        "similarity",
                    ],
                ),
            ],
        )
    }
    fn teaches(
        GuideChapterSnapshot {
            id,
            chapter_path,
            listed,
            chapter,
            runnable,
            dialects,
            turso,
            turso_matrix,
        }: GuideChapterSnapshot,
    ) -> Result<(), String> {
        let checked = assert_guide_snapshot(
            GuideChapterSnapshot {
                id,
                chapter_path,
                listed,
                chapter,
                runnable,
                dialects,
                turso,
                turso_matrix,
            },
            &[
                "join_for",
                "eq_any",
                "filter_agg",
                "distinct_on",
                "pl::exists",
                "loop_step",
                "lock_with",
                "exec_returning_model",
                "exec_returning_models",
                "inner_join_entity_for",
                "ts_headline",
                "setweight",
                "similarity",
            ],
            &["distinct_on", "lock_exclusive", "ts_headline", "pg_trgm"],
        );
        if let Err(reason) = checked {
            return Err(reason);
        }
        Ok(())
    }
    teaches(read())
}

// [spec:pgorm:req:db-fn.docs/test]
#[test]
fn db_functions_guide_covers_doors_and_codegen() -> Result<(), String> {
    fn read() -> GuideChapterSnapshot {
        read_guide_snapshot(
            "db-functions",
            "docs/guide/28-db-functions.md",
            pgorm_guide_support::db_functions_guide(),
            &[
                (
                    "pgorm-python/guide/32-db-functions.md",
                    &[
                        "db_function",
                        "DbParam",
                        "call_for",
                        "redacted=True",
                        "RETURNS TABLE",
                        ".batch(",
                        "functions_from_sql",
                    ],
                ),
                (
                    "pgorm-napi/guide/33-db-functions.md",
                    &[
                        "dbFunction",
                        "callFor",
                        "redacted: true",
                        "RETURNS TABLE",
                        ".batch(",
                        "functionsFromSql",
                    ],
                ),
            ],
        )
    }
    fn teaches(
        GuideChapterSnapshot {
            id,
            chapter_path,
            listed,
            chapter,
            runnable,
            dialects,
            turso,
            turso_matrix,
        }: GuideChapterSnapshot,
    ) -> Result<(), String> {
        let checked = assert_guide_snapshot(
            GuideChapterSnapshot {
                id,
                chapter_path,
                listed,
                chapter,
                runnable,
                dialects,
                turso,
                turso_matrix,
            },
            &[
                "#[pgorm::function(",
                "Redacted::new",
                "call_for",
                "RETURNS TABLE",
                "call_function",
                "functions_from_sql",
            ],
            &["DbFunctionCall", "SECURITY DEFINER"],
        );
        if let Err(reason) = checked {
            return Err(reason);
        }
        Ok(())
    }
    teaches(read())
}
