#![cfg(feature = "with-json")]
//! Processor reports (`Inventory::processor_report`) and customer offboarding
//! (`Inventory::export_scope` and `Inventory::dispose_scope`), offline and
//! against a scratch PostgreSQL 19 database.

use pgorm::{
    ColumnPairs, ColumnTypeExt, Connection, ConnectionMut, DatabaseConnection, Error, Every,
    NoContext, RelationDef, Schema, TableColumn, TableShape, Transact,
    personal::{
        ActivityDef, CategoryDef, Customer, DisposalReport, Erase, FunctionSecurity, Gate, HoldDef,
        Inventory, LayerSource, Link, Period, PeriodEnd, PersonalError, ProcessorReport,
        PseudonymKey, RecipientDef, RecipientKind, Retain, ScopeExport,
    },
    pgorm_query::{ColumnType, ForeignKeyAction, Name},
    tests_cfg::scoped::{CompanyAdmin, CompanyId},
};
use serde_json::{Value, json};

use crate::common::TestContext;
use crate::personal_declare_tests::{same, table};
use crate::personal_layer_live_tests::{KEY, migrated, pseudonym};
use crate::personal_layer_tests::{
    educator, platform_inventory, school, school_inventory, student,
};

/// A multi-tenant offboarding domain scoped by `CompanyId`, with:
/// - `account`: unscoped shared table (outside scope reach)
/// - `customer_invoice`: scoped parent holding held personal (`amount`),
///   non-held personal (`note` null, `tag` replace, `email` pseudonymise),
///   classified (`api_secret` null), and plain (`reference`) columns
/// - `invoice_item`: scoped child referencing `customer_invoice` ON DELETE
///   CASCADE, with personal (`description`) and plain (`qty`) columns
fn saas_tables() -> Vec<TableShape> {
    let hosting = RecipientDef::new("hosting", RecipientKind::Processor, ["NO", "DE"])
        .with_label("Cloud hosting");
    let billing_vendor = RecipientDef::new("billing_vendor", RecipientKind::ThirdParty, ["US"])
        .with_label("Billing vendor");

    let controller_act = ActivityDef::new(
        "platform_accounts",
        ["operating user accounts across tenants"],
        Gate::None,
        Vec::<String>::new(),
    )
    .with_label("Platform accounts")
    .with_recipient(hosting.clone());

    let invoicing = ActivityDef::new(
        "tenant_invoicing",
        ["issuing invoices", "tax bookkeeping"],
        Gate::None,
        ["automated late-fee flagging"],
    )
    .with_label("Tenant invoicing")
    .with_recipient(billing_vendor)
    .with_recipient(hosting)
    .as_processor();

    let archival = ActivityDef::new(
        "tenant_archival",
        ["storing tenant invoice items"],
        Gate::None,
        Vec::<String>::new(),
    )
    .with_label("Tenant archival")
    .as_processor();

    let tax_hold = HoldDef::new("tax_records").with_label("Tax records");
    let invoice_cat = CategoryDef::personal(
        "invoice_amount",
        [invoicing.clone()],
        Retain::For {
            period: Period::Years(6),
            from: Some("issued_at".to_owned()),
        },
        Erase::Null,
    )
    .with_label("Invoice amount")
    .with_hold(tax_hold);

    let note_cat = CategoryDef::personal(
        "invoice_note",
        [invoicing.clone()],
        Retain::UntilErasure,
        Erase::Null,
    )
    .with_label("Invoice note");

    let tag_cat = CategoryDef::personal(
        "invoice_tag",
        [invoicing.clone()],
        Retain::UntilErasure,
        Erase::Replace("[erased]".into()),
    )
    .with_label("Invoice tag");

    let email_cat = CategoryDef::personal(
        "billing_email",
        [invoicing],
        Retain::UntilErasure,
        Erase::Pseudonymise,
    )
    .with_label("Billing email");

    let item_cat =
        CategoryDef::personal("item_desc", [archival], Retain::UntilErasure, Erase::Null)
            .with_label("Item description");

    let account_cat = CategoryDef::personal(
        "account_name",
        [controller_act],
        Retain::UntilErasure,
        Erase::Null,
    )
    .with_label("Account name");

    let secret_cat = CategoryDef::classified("api_secret", Retain::UntilDeleted, Erase::Null)
        .with_label("API secret");

    let account = TableShape::new(
        table("account"),
        vec![
            TableColumn::new("id", ColumnType::BigInteger.def().subject(educator())),
            TableColumn::new(
                "name",
                ColumnType::Text
                    .def()
                    .nullable()
                    .personal(account_cat, Link::Row),
            ),
        ],
    )
    .and_then(|s| s.with_primary_key(&["id"]))
    .expect("account shape");

    let customer_invoice = TableShape::new(
        table("customer_invoice"),
        vec![
            TableColumn::new("id", ColumnType::Integer.def()),
            TableColumn::new("company_id", ColumnType::BigInteger.def()),
            TableColumn::new(
                "educator_id",
                ColumnType::BigInteger.def().subject(educator()),
            ),
            TableColumn::new(
                "issued_at",
                ColumnType::TimestampWithTimeZone.def().nullable(),
            ),
            TableColumn::new("reference", ColumnType::Text.def()),
            TableColumn::new(
                "amount",
                ColumnType::Text
                    .def()
                    .nullable()
                    .personal(invoice_cat, Link::Row),
            ),
            TableColumn::new(
                "note",
                ColumnType::Text
                    .def()
                    .nullable()
                    .personal(note_cat, Link::Row),
            ),
            TableColumn::new(
                "tag",
                ColumnType::Text
                    .def()
                    .nullable()
                    .personal(tag_cat, Link::Row),
            ),
            TableColumn::new(
                "email",
                ColumnType::Text
                    .def()
                    .nullable()
                    .personal(email_cat, Link::Row),
            ),
            TableColumn::new(
                "api_secret",
                ColumnType::Text.def().nullable().classified(secret_cat),
            ),
        ],
    )
    .and_then(|s| s.with_primary_key(&["id"]))
    .and_then(|s| s.with_scope::<CompanyId>("company_id"))
    .expect("customer_invoice shape");

    let mut inv_rel = RelationDef::belongs_to(
        table("invoice_item"),
        table("customer_invoice"),
        ColumnPairs::new(Name::runtime("invoice_id"), Name::runtime("id")),
    );
    inv_rel.on_delete = Some(ForeignKeyAction::Cascade);

    let invoice_item = TableShape::new(
        table("invoice_item"),
        vec![
            TableColumn::new("id", ColumnType::Integer.def()),
            TableColumn::new("company_id", ColumnType::BigInteger.def()),
            TableColumn::new("invoice_id", ColumnType::Integer.def()),
            TableColumn::new(
                "student_id",
                ColumnType::BigInteger.def().subject(student()),
            ),
            TableColumn::new("qty", ColumnType::Integer.def()),
            TableColumn::new(
                "description",
                ColumnType::Text
                    .def()
                    .nullable()
                    .personal(item_cat, Link::Row),
            ),
        ],
    )
    .and_then(|s| s.with_primary_key(&["id"]))
    .and_then(|s| s.with_scope::<CompanyId>("company_id"))
    .and_then(|s| s.with_relation("CustomerInvoice", inv_rel))
    .expect("invoice_item shape");

    vec![account, customer_invoice, invoice_item]
}

fn saas_inventory(security: FunctionSecurity) -> Inventory<(), CompanyId> {
    let mut builder = Inventory::<(), CompanyId>::new();
    for shape in saas_tables() {
        builder = builder.shape(shape);
    }
    builder
        .functions(security)
        .evidence(Period::Years(3), HoldDef::new("consent_records"))
        .build()
        .expect("the saas inventory builds")
}

const SAAS_ROWS: &str = "
    INSERT INTO account VALUES (1, 'Ada'), (2, 'Bo');
    INSERT INTO customer_invoice VALUES
        (1, 7, 1, now() - interval '7 years', 'INV-OLD', '100', 'old note', 'old tag', 'old@c7.test', 'sec_old'),
        (2, 7, 1, '2026-06-01 00:00:00+00', 'INV-HOLD', '200', 'held note', 'held tag', 'held@c7.test', 'sec_held'),
        (3, 7, 2, NULL, 'INV-DRAFT', '300', 'draft note', 'draft tag', NULL, 'sec_draft'),
        (4, 8, 1, '2026-06-01 00:00:00+00', 'INV-OTHER', '400', 'c8 note', 'c8 tag', 'keep@c8.test', 'sec_c8');
    INSERT INTO invoice_item VALUES
        (10, 7, 1, 100, 2, 'Widget A'),
        (11, 7, 2, 100, 1, 'Widget B'),
        (12, 8, 4, 101, 5, 'Widget C8');
    INSERT INTO pgorm_personal.choices_educator (id, company_id, activity, kind, statement, by) VALUES
        (1, 7, 'tenant_invoicing', 'opt_in', 'v1', 'ada'),
        (1, 8, 'tenant_invoicing', 'opt_in', 'v1', 'ada'),
        (1, NULL, 'platform_accounts', 'opt_out', 'v2', 'ada');
    INSERT INTO pgorm_personal.choices_student (id, company_id, activity, kind) VALUES
        (100, 7, 'tenant_archival', 'opt_in');
    INSERT INTO pgorm_personal.disclosed_educator (id, company_id, recipient, activity, categories, source, authority) VALUES
        (1, 7, 'billing_vendor', 'tenant_invoicing', '{invoice_amount}', 'billing job', 'contract'),
        (1, 8, 'billing_vendor', 'tenant_invoicing', '{invoice_amount}', 'billing job', 'contract'),
        (1, NULL, 'hosting', 'platform_accounts', '{account_name}', 'backup', 'ops');
    INSERT INTO pgorm_personal.disclosed_student (id, company_id, recipient, activity, categories) VALUES
        (100, 7, 'hosting', 'tenant_archival', '{item_desc}');
";

async fn saas_snapshot(db: &DatabaseConnection) -> Result<Value, Error> {
    Ok(db
        .query_one(
            "SELECT jsonb_build_array(
                (SELECT COALESCE(jsonb_agg(jsonb_build_array(id, name) ORDER BY id), '[]') FROM account),
                (SELECT COALESCE(jsonb_agg(jsonb_build_array(id, company_id, reference, amount, note, tag, email, api_secret) ORDER BY id), '[]') FROM customer_invoice),
                (SELECT COALESCE(jsonb_agg(jsonb_build_array(id, company_id, invoice_id, qty, description) ORDER BY id), '[]') FROM invoice_item),
                (SELECT COALESCE(jsonb_agg(jsonb_build_array(id, company_id, kind) ORDER BY seq), '[]') FROM pgorm_personal.choices_educator),
                (SELECT COALESCE(jsonb_agg(jsonb_build_array(id, company_id, kind) ORDER BY seq), '[]') FROM pgorm_personal.choices_student),
                (SELECT COALESCE(jsonb_agg(jsonb_build_array(id, company_id, recipient) ORDER BY seq), '[]') FROM pgorm_personal.disclosed_educator),
                (SELECT COALESCE(jsonb_agg(jsonb_build_array(id, company_id, recipient) ORDER BY seq), '[]') FROM pgorm_personal.disclosed_student)
            )",
            &[],
        )
        .await?
        .get(0))
}

fn sqlstate<T: std::fmt::Debug>(result: Result<T, Error>) -> String {
    match result {
        Err(Error::Postgres(error)) => error
            .code()
            .map_or_else(|| error.to_string(), |code| code.code().to_owned()),
        other => format!("{other:?}"),
    }
}

// [spec:pgorm:req:personal.processor-report/test]    `processor_report` returns one section per customer with its name, contact and context, containing only activities marked `processor`, each with its purposes, categories and retention, recipients with kinds and countries, and automated decisions; it serializes to JSON and displays as Markdown, and handles empty customer lists and inventories without processor activities
#[test]
fn processor_report_lists_customer_activities() -> Result<(), String> {
    struct Reports {
        full: ProcessorReport,
        markdown: String,
        json: Value,
        empty_customers: ProcessorReport,
        no_processor: ProcessorReport,
    }
    fn generate() -> Reports {
        let saas = saas_inventory(FunctionSecurity::Definer);
        let customers = [
            Customer::new("Acme Corp", "dpo@acme.example", "company_id = 7"),
            Customer::new(
                "Northwind Ltd",
                "privacy@northwind.example",
                "company_id = 8",
            ),
        ];
        let full = saas.processor_report(&customers);
        let markdown = full.to_string();
        let json = serde_json::to_value(&full).expect("ProcessorReport serializes");
        let empty_customers = saas.processor_report(&[]);
        let controller_only = school_inventory(school(), FunctionSecurity::Invoker);
        let no_processor = controller_only.processor_report(&customers[..1]);
        Reports {
            full,
            markdown,
            json,
            empty_customers,
            no_processor,
        }
    }
    fn check(
        Reports {
            full,
            markdown,
            json,
            empty_customers,
            no_processor,
        }: Reports,
    ) -> Result<(), String> {
        same(
            "the customers in order",
            full.sections
                .iter()
                .map(|s| {
                    (
                        s.customer.name.as_str(),
                        s.customer.contact.as_str(),
                        s.customer.context.as_str(),
                    )
                })
                .collect::<Vec<_>>(),
            vec![
                ("Acme Corp", "dpo@acme.example", "company_id = 7"),
                (
                    "Northwind Ltd",
                    "privacy@northwind.example",
                    "company_id = 8",
                ),
            ],
        )?;
        same(
            "only processor activities are included, never controller activities",
            full.sections[0]
                .activities
                .iter()
                .map(|a| a.name.as_str())
                .collect::<Vec<_>>(),
            vec!["tenant_archival", "tenant_invoicing"],
        )?;
        let invoicing = &full.sections[0].activities[1];
        same(
            "tenant_invoicing details",
            (
                invoicing.label.as_str(),
                invoicing.purposes.clone(),
                invoicing
                    .categories
                    .iter()
                    .map(|c| c.name())
                    .collect::<Vec<_>>(),
                invoicing
                    .recipients
                    .iter()
                    .map(|r| (r.name(), r.kind().as_str(), r.countries().to_vec()))
                    .collect::<Vec<_>>(),
                invoicing.automated_decisions.clone(),
            ),
            (
                "Tenant invoicing",
                vec!["issuing invoices".to_owned(), "tax bookkeeping".to_owned()],
                vec![
                    "billing_email",
                    "invoice_amount",
                    "invoice_note",
                    "invoice_tag",
                ],
                vec![
                    ("billing_vendor", "third_party", vec!["US".to_owned()]),
                    (
                        "hosting",
                        "processor",
                        vec!["NO".to_owned(), "DE".to_owned()],
                    ),
                ],
                vec!["automated late-fee flagging".to_owned()],
            ),
        )?;
        let expected_md = "\
# Processor report

## Acme Corp

- Contact: dpo@acme.example
- Context: company_id = 7

### Tenant archival (`tenant_archival`)

- Purposes: storing tenant invoice items
- Categories:
  - Item description (`item_desc`): until erasure
- Recipients: none
- Automated decisions: none

### Tenant invoicing (`tenant_invoicing`)

- Purposes: issuing invoices, tax bookkeeping
- Categories:
  - Billing email (`billing_email`): until erasure
  - Invoice amount (`invoice_amount`): 6 years from `issued_at` (held for Tax records)
  - Invoice note (`invoice_note`): until erasure
  - Invoice tag (`invoice_tag`): until erasure
- Recipients:
  - Billing vendor (`billing_vendor`): third_party (US)
  - Cloud hosting (`hosting`): processor (NO, DE)
- Automated decisions: automated late-fee flagging

## Northwind Ltd

- Contact: privacy@northwind.example
- Context: company_id = 8

### Tenant archival (`tenant_archival`)

- Purposes: storing tenant invoice items
- Categories:
  - Item description (`item_desc`): until erasure
- Recipients: none
- Automated decisions: none

### Tenant invoicing (`tenant_invoicing`)

- Purposes: issuing invoices, tax bookkeeping
- Categories:
  - Billing email (`billing_email`): until erasure
  - Invoice amount (`invoice_amount`): 6 years from `issued_at` (held for Tax records)
  - Invoice note (`invoice_note`): until erasure
  - Invoice tag (`invoice_tag`): until erasure
- Recipients:
  - Billing vendor (`billing_vendor`): third_party (US)
  - Cloud hosting (`hosting`): processor (NO, DE)
- Automated decisions: automated late-fee flagging
";
        same("the Markdown output", markdown.as_str(), expected_md)?;
        same(
            "the JSON serialization",
            (
                json["sections"][0]["customer"]["name"].clone(),
                json["sections"][0]["activities"][1]["categories"][1]["retain_for"].clone(),
                json["sections"][0]["activities"][1]["recipients"][1]["kind"].clone(),
                json["sections"][0]["activities"][1]["automated_decisions"].clone(),
            ),
            (
                json!("Acme Corp"),
                json!("6 years"),
                json!("processor"),
                json!(["automated late-fee flagging"]),
            ),
        )?;
        same(
            "empty customers list",
            (
                empty_customers.sections.len(),
                empty_customers.to_string().as_str(),
            ),
            (0, "# Processor report\n"),
        )?;
        same(
            "inventory with no processor activities",
            (
                no_processor.sections[0].activities.is_empty(),
                no_processor
                    .to_string()
                    .contains("No processor activities declared."),
            ),
            (true, true),
        )
    }
    check(generate())
}

// [spec:pgorm:req:personal.offboarding/test]    the layer emits `export_scope` (`STABLE`) and `dispose_scope` (`VOLATILE`) only for inventories with scopes, with one parameter per scope and no `every`, under the chosen security and `search_path`, revoked from `PUBLIC`, kept by `drop_undeclared`, and passing PostgreSQL 19 grammar validation; only a disposal that can pseudonymise kept rows checks for a key
#[test]
fn scope_functions_emitted_only_when_scoped() -> Result<(), String> {
    struct LayerSqlCheck {
        unscoped_has_scope_fns: bool,
        saas_export_sig: bool,
        saas_dispose_sig: bool,
        saas_revoked: Vec<bool>,
        saas_declared: Vec<bool>,
        saas_key_check: bool,
        platform_key_check: bool,
        invoker_security: bool,
        parses: Result<(), String>,
    }
    fn generate() -> LayerSqlCheck {
        let unscoped = school_inventory(school(), FunctionSecurity::Invoker)
            .migration_file("m1")
            .text()
            .to_owned();
        let saas_definer = saas_inventory(FunctionSecurity::Definer)
            .migration_file("m2")
            .text()
            .to_owned();
        let saas_invoker = saas_inventory(FunctionSecurity::Invoker)
            .migration_file("m3")
            .text()
            .to_owned();
        let platform_text = platform_inventory().migration_file("m4").text().to_owned();
        let drop_pos = saas_definer
            .rfind("DO $pgorm$")
            .unwrap_or(saas_definer.len());
        let drop_block = &saas_definer[drop_pos..];
        let sigs = [
            "\"pgorm_personal\".\"export_scope\"(bigint)",
            "\"pgorm_personal\".\"dispose_scope\"(bigint, bytea)",
        ];
        LayerSqlCheck {
            unscoped_has_scope_fns: unscoped.contains("export_scope")
                || unscoped.contains("dispose_scope"),
            saas_export_sig: saas_definer.contains(
                "CREATE OR REPLACE FUNCTION \"pgorm_personal\".\"export_scope\"(\"company_id\" \
                 bigint)\nRETURNS jsonb\nLANGUAGE plpgsql\nSTABLE\nSECURITY DEFINER\nSET \
                 search_path = pg_catalog, pg_temp\n",
            ),
            saas_dispose_sig: saas_definer.contains(
                "CREATE OR REPLACE FUNCTION \"pgorm_personal\".\"dispose_scope\"(\"company_id\" \
                 bigint, \"key\" bytea DEFAULT NULL)\nRETURNS jsonb\nLANGUAGE \
                 plpgsql\nVOLATILE\nSECURITY DEFINER\nSET search_path = pg_catalog, pg_temp\n",
            ),
            saas_revoked: sigs
                .iter()
                .map(|sig| {
                    saas_definer.contains(&format!("REVOKE ALL ON FUNCTION {sig} FROM PUBLIC;"))
                })
                .collect(),
            saas_declared: sigs
                .iter()
                .map(|sig| drop_block.contains(&format!("'{sig}'")))
                .collect(),
            saas_key_check: saas_definer
                .contains("pgorm: dispose_scope pseudonymises billing_email and was given no key"),
            platform_key_check: platform_text.contains("pgorm: dispose_scope pseudonymises"),
            invoker_security: saas_invoker.contains(
                "CREATE OR REPLACE FUNCTION \"pgorm_personal\".\"export_scope\"(\"company_id\" \
                 bigint)\nRETURNS jsonb\nLANGUAGE plpgsql\nSTABLE\nSECURITY INVOKER\n",
            ),
            parses: pgorm::sql_check::check_sql(&saas_definer).map_err(|e| e.to_string()),
        }
    }
    fn check(
        LayerSqlCheck {
            unscoped_has_scope_fns,
            saas_export_sig,
            saas_dispose_sig,
            saas_revoked,
            saas_declared,
            saas_key_check,
            platform_key_check,
            invoker_security,
            parses,
        }: LayerSqlCheck,
    ) -> Result<(), String> {
        same(
            "unscoped inventory omits scope functions",
            unscoped_has_scope_fns,
            false,
        )?;
        same("export_scope signature and security", saas_export_sig, true)?;
        same(
            "dispose_scope signature and security",
            saas_dispose_sig,
            true,
        )?;
        same(
            "scope functions revoked from PUBLIC",
            saas_revoked,
            vec![true, true],
        )?;
        same(
            "scope functions kept by drop_undeclared",
            saas_declared,
            vec![true, true],
        )?;
        same(
            "saas dispose_scope checks key for billing_email",
            saas_key_check,
            true,
        )?;
        same(
            "platform dispose_scope needs no key",
            platform_key_check,
            false,
        )?;
        same("invoker security honored", invoker_security, true)?;
        same("PostgreSQL 19 grammar check", parses, Ok(()))
    }
    check(generate())
}

// [spec:pgorm:req:personal.offboarding/test]    `export_scope` runs on a read-only connection, returns every row with all columns as JSON of every scoped table in erasure order (children before parents) and every choice and disclosure record under those exact scope values (excluding other scopes, unscoped tables and `Every` records); its `Debug` masks values and subject identifiers while `Serialize` writes them
#[pgorm_macros::test]
async fn export_scope_reads_rows_and_records_in_order() -> Result<(), String> {
    struct Exported {
        export: ScopeExport,
        digest: String,
    }
    async fn run(ctx: &TestContext) -> Result<Exported, String> {
        let produced: Result<Exported, Error> = async {
            let inventory = saas_inventory(FunctionSecurity::Definer);
            let db = migrated(ctx, &saas_tables(), &inventory.migration_file("m1")).await?;
            db.batch_execute(SAAS_ROWS).await?;
            let export = inventory
                .export_scope(&db.read_only(), &CompanyId(7))
                .await?;
            Ok(Exported {
                export,
                digest: inventory.digest(),
            })
        }
        .await;
        produced.map_err(|e| e.to_string())
    }
    fn check(produced: Result<Exported, String>) -> Result<(), String> {
        let Exported { export, digest } = produced?;
        same("the digest", export.digest.clone(), digest)?;
        same(
            "the scopes",
            Value::Object(export.scopes.clone()),
            json!({"company_id": 7}),
        )?;
        same(
            "tables in erasure order (child before parent), unscoped excluded",
            export
                .tables
                .iter()
                .map(|t| (t.schema.as_str(), t.table.as_str(), t.rows.len()))
                .collect::<Vec<_>>(),
            vec![
                ("public", "invoice_item", 2),
                ("public", "customer_invoice", 3),
            ],
        )?;
        same(
            "all columns of invoice_item exported",
            Value::Object(export.tables[0].rows[0].clone()),
            json!({
                "id": 10,
                "company_id": 7,
                "invoice_id": 1,
                "student_id": 100,
                "qty": 2,
                "description": "Widget A"
            }),
        )?;
        same(
            "all columns of customer_invoice exported, including plain and classified",
            (
                export.tables[1].rows[1]["reference"].clone(),
                export.tables[1].rows[1]["amount"].clone(),
                export.tables[1].rows[1]["api_secret"].clone(),
                export.tables[1].rows[1]["email"].clone(),
            ),
            (
                json!("INV-HOLD"),
                json!("200"),
                json!("sec_held"),
                json!("held@c7.test"),
            ),
        )?;
        same(
            "choices under exact scope 7 across both subjects (no scope 8 or Every)",
            export
                .choices
                .iter()
                .map(|c| {
                    (
                        c.subject.as_str(),
                        c.id.clone(),
                        c.record.activity.as_deref(),
                        c.record.statement.as_deref(),
                    )
                })
                .collect::<Vec<_>>(),
            vec![
                ("educator", json!(1), Some("tenant_invoicing"), Some("v1")),
                ("student", json!(100), Some("tenant_archival"), None),
            ],
        )?;
        same(
            "disclosures under exact scope 7 across both subjects",
            export
                .disclosures
                .iter()
                .map(|d| {
                    (
                        d.subject.as_str(),
                        d.id.clone(),
                        d.record.recipient.as_str(),
                    )
                })
                .collect::<Vec<_>>(),
            vec![
                ("educator", json!(1), "billing_vendor"),
                ("student", json!(100), "hosting"),
            ],
        )?;
        let debug = format!("{export:?}");
        same(
            "Debug masks row values, subject IDs and choice `by`",
            (
                debug.contains("held@c7.test"),
                debug.contains("sec_held"),
                debug.contains("Widget A"),
                debug.contains("ada"),
                debug.contains("<personal>"),
            ),
            (false, false, false, false, true),
        )?;
        let serialized = serde_json::to_string(&export).map_err(|e| e.to_string())?;
        same(
            "Serialize writes every value",
            (
                serialized.contains("held@c7.test"),
                serialized.contains("sec_held"),
                serialized.contains("Widget A"),
            ),
            (true, true, true),
        )
    }
    let ctx = TestContext::new("personal_customers_export_scope").await;
    let produced = run(&ctx).await;
    ctx.delete().await;
    check(produced)
}

// [spec:pgorm:req:personal.offboarding/test]    `dispose_scope` deletes rows in erasure order (children before parents) and matching choices and disclosures, keeping rows whose held field's period runs (or whose clock is `NULL`, `until` absent) while erasing their other personal and classified fields by their categories (pseudonymising with `Keyed::dispose_scope`); refuses unkeyed disposal when a held table pseudonymises; rolls back on a transaction; is idempotent on a second call; leaves other scopes, `Every` records and unscoped tables untouched; and SQL raises `22004` on NULL scope or NULL key
#[pgorm_macros::test]
async fn dispose_scope_deletes_and_keeps_held_rows() -> Result<(), String> {
    struct Disposed {
        unkeyed_err: String,
        untouched_after_unkeyed: bool,
        rolled_back: bool,
        first: DisposalReport,
        second: DisposalReport,
        after: Value,
        null_scope_state: String,
        null_key_state: String,
        other_company_until: Option<PeriodEnd>,
    }
    async fn run(ctx: &TestContext) -> Result<Disposed, String> {
        let produced: Result<Disposed, Error> = async {
            let inventory = saas_inventory(FunctionSecurity::Definer);
            let db = migrated(ctx, &saas_tables(), &inventory.migration_file("m1")).await?;
            db.batch_execute(SAAS_ROWS).await?;
            let before = saas_snapshot(&db).await?;

            let unkeyed_err = match inventory.dispose_scope(&db, &CompanyId(7)).await {
                Err(Error::Personal(err)) => err.to_string(),
                other => format!("{other:?}"),
            };
            let untouched_after_unkeyed = saas_snapshot(&db).await? == before;

            let key = PseudonymKey::new(KEY)?;
            let mut conn = ctx.db.get().await?;
            let rolled = conn
                .transaction(async |tx| {
                    inventory
                        .key(&key)
                        .dispose_scope(&*tx, &CompanyId(7))
                        .await?;
                    Err::<(), Error>(Error::Custom("abort offboarding".to_owned()))
                })
                .await;
            drop(conn);
            let rolled_back = rolled.is_err() && saas_snapshot(&db).await? == before;

            let first = inventory
                .key(&key)
                .dispose_scope(&db, &CompanyId(7))
                .await?;
            let second = inventory
                .key(&key)
                .dispose_scope(&db, &CompanyId(7))
                .await?;
            let after = saas_snapshot(&db).await?;

            let other = inventory
                .key(&key)
                .dispose_scope(&db, &CompanyId(8))
                .await?;
            let other_company_until = other
                .tables
                .iter()
                .find(|t| t.table == "customer_invoice")
                .and_then(|t| t.held.first())
                .and_then(|h| h.until);

            let null_scope_state = sqlstate(
                db.query_one("SELECT pgorm_personal.export_scope(NULL::bigint)", &[])
                    .await,
            );
            let null_key_state = sqlstate(
                db.query_one(
                    "SELECT pgorm_personal.dispose_scope(7::bigint, NULL::bytea)",
                    &[],
                )
                .await,
            );

            Ok(Disposed {
                unkeyed_err,
                untouched_after_unkeyed,
                rolled_back,
                first,
                second,
                after,
                null_scope_state,
                null_key_state,
                other_company_until,
            })
        }
        .await;
        produced.map_err(|e| e.to_string())
    }
    fn check(produced: Result<Disposed, String>) -> Result<(), String> {
        let Disposed {
            unkeyed_err,
            untouched_after_unkeyed,
            rolled_back,
            first,
            second,
            after,
            null_scope_state,
            null_key_state,
            other_company_until,
        } = produced?;
        same(
            "unkeyed disposal refused before sending",
            (unkeyed_err.as_str(), untouched_after_unkeyed),
            (
                "disposing of a scope pseudonymises `billing_email`, so it is given the key: \
                 `inventory.key(&key).dispose_scope(..)`",
                true,
            ),
        )?;
        same("transaction rollback restores all rows", rolled_back, true)?;
        same(
            "first disposal tables in erasure order",
            first
                .tables
                .iter()
                .map(|t| (t.table.as_str(), t.deleted, t.updated))
                .collect::<Vec<_>>(),
            vec![("invoice_item", 2, 0), ("customer_invoice", 1, 2)],
        )?;
        let inv = &first.tables[1];
        same(
            "erased fields on kept rows (personal null, replace, and classified null)",
            inv.erased
                .iter()
                .map(|f| {
                    (
                        f.column.as_str(),
                        f.category.as_str(),
                        f.erasure.as_str(),
                        f.rows,
                    )
                })
                .collect::<Vec<_>>(),
            vec![
                ("note", "invoice_note", "null", 2),
                ("tag", "invoice_tag", "replace", 2),
                ("api_secret", "api_secret", "null", 2),
            ],
        )?;
        same(
            "pseudonymised field on kept rows (NULL email not counted)",
            inv.pseudonymised
                .iter()
                .map(|f| (f.column.as_str(), f.category.as_str(), f.rows))
                .collect::<Vec<_>>(),
            vec![("email", "billing_email", 1)],
        )?;
        same(
            "held field on kept rows (until is None because row 3 has NULL clock)",
            inv.held
                .iter()
                .map(|h| {
                    (
                        h.column.as_str(),
                        h.category.as_str(),
                        h.hold.as_str(),
                        h.rows,
                        h.until,
                    )
                })
                .collect::<Vec<_>>(),
            vec![("amount", "invoice_amount", "tax_records", 2, None)],
        )?;
        same(
            "unscoped table reported in outside",
            first
                .outside
                .iter()
                .map(|o| o.table.as_str())
                .collect::<Vec<_>>(),
            vec!["account"],
        )?;
        same(
            "choices and disclosures deleted for scope 7",
            (first.records.choices, first.records.disclosures),
            (2, 2),
        )?;
        same(
            "second disposal changes nothing",
            (
                second
                    .tables
                    .iter()
                    .map(|t| {
                        (
                            t.table.as_str(),
                            t.deleted,
                            t.updated,
                            t.erased.len(),
                            t.pseudonymised.len(),
                            t.held.len(),
                        )
                    })
                    .collect::<Vec<_>>(),
                second.records.choices,
                second.records.disclosures,
            ),
            (vec![("customer_invoice", 0, 0, 0, 0, 1)], 0, 0),
        )?;
        same(
            "database state after disposing company 7 (company 8, Every records, and account untouched)",
            after,
            json!([
                [[1, "Ada"], [2, "Bo"]],
                [
                    [
                        2,
                        7,
                        "INV-HOLD",
                        "200",
                        null,
                        "[erased]",
                        pseudonym("held@c7.test", &KEY),
                        null
                    ],
                    [3, 7, "INV-DRAFT", "300", null, "[erased]", null, null],
                    [
                        4,
                        8,
                        "INV-OTHER",
                        "400",
                        "c8 note",
                        "c8 tag",
                        "keep@c8.test",
                        "sec_c8"
                    ]
                ],
                [[12, 8, 4, 5, "Widget C8"]],
                [[1, 8, "opt_in"], [1, null, "opt_out"]],
                [],
                [[1, 8, "billing_vendor"], [1, null, "hosting"]],
                []
            ]),
        )?;
        same(
            "held row with concrete clock reports exact period end",
            other_company_until,
            Some(PeriodEnd::At(
                "2032-06-01T00:00:00Z".parse().map_err(|e| format!("{e}"))?,
            )),
        )?;
        same(
            "SQL raises 22004 on NULL scope or NULL key",
            (null_scope_state.as_str(), null_key_state.as_str()),
            ("22004", "22004"),
        )
    }
    let ctx = TestContext::new("personal_customers_dispose_scope").await;
    let produced = run(&ctx).await;
    ctx.delete().await;
    check(produced)
}

// [spec:pgorm:req:personal.offboarding/test]    `export_scope` and `dispose_scope` refuse an unscoped inventory (`Unscoped`), any context holding a scope of the inventory under `Every` (`EveryScope`), and a missing or drifted layer (`Drift`), without reading or changing anything
#[pgorm_macros::test]
async fn offboarding_refuses_unscoped_every_and_drift() -> Result<(), String> {
    struct Refused {
        unscoped_export: Option<PersonalError>,
        unscoped_dispose: Option<PersonalError>,
        every_export: Option<PersonalError>,
        every_dispose: Option<PersonalError>,
        partial_every_export: Option<PersonalError>,
        partial_every_dispose: Option<PersonalError>,
        missing_export: Option<PersonalError>,
        drifted_export: Option<PersonalError>,
        drifted_dispose: Option<PersonalError>,
        untouched: bool,
        digests: (String, String),
    }
    fn personal<T>(result: Result<T, Error>) -> Option<PersonalError> {
        match result {
            Err(Error::Personal(err)) => Some(err),
            _ => None,
        }
    }
    async fn run(ctx: &TestContext) -> Result<Refused, String> {
        let produced: Result<Refused, Error> = async {
            let db = ctx.db.get().await?;
            let schema = Schema::new();
            for shape in &saas_tables() {
                db.batch_execute(&schema.create_table_from_shape(shape)?.to_string())
                    .await?;
            }
            let unscoped = school_inventory(school(), FunctionSecurity::Invoker);
            let saas_invoker = saas_inventory(FunctionSecurity::Invoker);
            let saas_definer = saas_inventory(FunctionSecurity::Definer);
            let plat = platform_inventory();
            let admin = CompanyAdmin {
                company: CompanyId(7),
                users: Every::new(),
            };
            let key = PseudonymKey::new(KEY)?;

            let unscoped_export = personal(unscoped.export_scope(&db, &NoContext).await);
            let unscoped_dispose = personal(unscoped.dispose_scope(&db, &NoContext).await);
            let every_export = personal(
                saas_definer
                    .export_scope(&db, &Every::<CompanyId>::new())
                    .await,
            );
            let every_dispose = personal(
                saas_definer
                    .key(&key)
                    .dispose_scope(&db, &Every::<CompanyId>::new())
                    .await,
            );
            let partial_every_export = personal(plat.export_scope(&db, &admin).await);
            let partial_every_dispose = personal(plat.dispose_scope(&db, &admin).await);
            let missing_export = personal(saas_definer.export_scope(&db, &CompanyId(7)).await);

            db.batch_execute(saas_invoker.migration_file("m1").text())
                .await?;
            db.batch_execute(SAAS_ROWS).await?;
            let before = saas_snapshot(&db).await?;
            let drifted_export = personal(saas_definer.export_scope(&db, &CompanyId(7)).await);
            let drifted_dispose = personal(
                saas_definer
                    .key(&key)
                    .dispose_scope(&db, &CompanyId(7))
                    .await,
            );
            let untouched = saas_snapshot(&db).await? == before;

            Ok(Refused {
                unscoped_export,
                unscoped_dispose,
                every_export,
                every_dispose,
                partial_every_export,
                partial_every_dispose,
                missing_export,
                drifted_export,
                drifted_dispose,
                untouched,
                digests: (saas_invoker.digest(), saas_definer.digest()),
            })
        }
        .await;
        produced.map_err(|e| e.to_string())
    }
    fn check(produced: Result<Refused, String>) -> Result<(), String> {
        let Refused {
            unscoped_export,
            unscoped_dispose,
            every_export,
            every_dispose,
            partial_every_export,
            partial_every_dispose,
            missing_export,
            drifted_export,
            drifted_dispose,
            untouched,
            digests: (frozen, current),
        } = produced?;
        same(
            "unscoped export_scope",
            unscoped_export,
            Some(PersonalError::Unscoped {
                call: "export_scope",
            }),
        )?;
        same(
            "unscoped dispose_scope",
            unscoped_dispose,
            Some(PersonalError::Unscoped {
                call: "dispose_scope",
            }),
        )?;
        same(
            "Every export_scope",
            every_export,
            Some(PersonalError::EveryScope {
                call: "export_scope",
                scope: "CompanyId",
            }),
        )?;
        same(
            "Every dispose_scope",
            every_dispose,
            Some(PersonalError::EveryScope {
                call: "dispose_scope",
                scope: "CompanyId",
            }),
        )?;
        same(
            "partial Every export_scope",
            partial_every_export,
            Some(PersonalError::EveryScope {
                call: "export_scope",
                scope: "UserId",
            }),
        )?;
        same(
            "partial Every dispose_scope",
            partial_every_dispose,
            Some(PersonalError::EveryScope {
                call: "dispose_scope",
                scope: "UserId",
            }),
        )?;
        same(
            "missing layer",
            missing_export,
            Some(PersonalError::Drift {
                from: LayerSource::Database,
                frozen: None,
                current: current.clone(),
            }),
        )?;
        same(
            "drifted export_scope",
            drifted_export,
            Some(PersonalError::Drift {
                from: LayerSource::Database,
                frozen: Some(frozen.clone()),
                current: current.clone(),
            }),
        )?;
        same(
            "drifted dispose_scope",
            drifted_dispose,
            Some(PersonalError::Drift {
                from: LayerSource::Database,
                frozen: Some(frozen),
                current,
            }),
        )?;
        same("nothing changed after refusals", untouched, true)
    }
    let ctx = TestContext::new("personal_customers_refusals").await;
    let produced = run(&ctx).await;
    ctx.delete().await;
    check(produced)
}
