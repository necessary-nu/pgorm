use pgorm::entity::prelude::*;
use pgorm::metric::{BudgetedConnection, QueryBudget};
use pgorm::tests_cfg::scoped::{CompanyAdmin, CompanyId, Member, UserId};
use pgorm::{ReadBatch, Redacted};

use crate::common::TestContext;

#[derive(Debug, Clone, PartialEq, Eq, FromQueryResult)]
struct LedgerRow {
    id: i64,
    label: String,
    amount: i64,
}

#[pgorm::function(schema = "public", name = "fn_add", reads, returns = "scalar")]
fn fn_add(a: i32, b: i32) -> i32 {}

#[pgorm::function(name = "fn_touch_void")]
fn fn_touch_void(note: String) {}

#[pgorm::function(name = "fn_maybe_label", reads, returns = "opt_scalar")]
fn fn_maybe_label(id: i64) -> Option<String> {}

pgorm::db_fn! {
    #[pgorm(schema = "public", name = "door_list_entries", reads, returns = "rows")]
    fn door_list_entries(
        #[pgorm(scope)] company_id: CompanyId,
        #[pgorm(scope)] author_id: Option<UserId>,
    ) -> Vec<LedgerRow>;

    #[pgorm(name = "door_post_entry", writes, returns = "row")]
    fn door_post_entry(
        #[pgorm(scope)] company_id: CompanyId,
        #[pgorm(scope)] author_id: UserId,
        label: String,
        #[pgorm(cast = "bigint")] amount: i64,
    ) -> LedgerRow;

    #[pgorm(name = "door_find_one", reads, returns = "opt_row")]
    fn door_find_one(
        #[pgorm(scope)] company_id: CompanyId,
        target_id: i64,
    ) -> Option<LedgerRow>;

    #[pgorm(name = "door_check_secret", writes, returns = "scalar")]
    fn door_check_secret(secret: Redacted<String>) -> bool;
}

fn check_eq<T: PartialEq + std::fmt::Debug>(
    label: &str,
    actual: T,
    expected: T,
) -> Result<(), String> {
    if actual != expected {
        return Err(format!("{label}: expected {expected:?}, got {actual:?}"));
    }
    Ok(())
}

// [spec:pgorm:def:db-fn.declare/test]
// [spec:pgorm:sem:db-fn.execution/test]
// [spec:pgorm:sem:db-fn.scoped/test]
#[pgorm_macros::test]
async fn typed_db_functions_and_doors_live() -> Result<(), String> {
    struct Observed {
        sum_on_ro: i32,
        maybe_none: Option<String>,
        maybe_some: Option<String>,
        posted_label: String,
        member_rows_len: usize,
        admin_rows_len: usize,
        every_required_refused: bool,
        opt_row_missing_is_none: bool,
        opt_row_found_label: Option<String>,
        batched_sum_and_count: (i32, usize),
        redacted_error_scrubbed: bool,
        budget_queries_counted: usize,
    }

    async fn produce() -> Result<Observed, String> {
        async {
            let ctx = TestContext::new("db_functions_live").await;
            let db = ctx.db.get().await?;
            db.batch_execute(
                "CREATE TABLE ledger_entry (
                     id bigserial PRIMARY KEY,
                     company_id bigint NOT NULL,
                     author_id bigint NOT NULL,
                     label text NOT NULL,
                     amount bigint NOT NULL
                 );
                 CREATE TABLE touch_log (note text NOT NULL);

                 CREATE FUNCTION public.fn_add(a int, b int) RETURNS int
                 LANGUAGE sql IMMUTABLE AS $$ SELECT a + b $$;

                 CREATE FUNCTION fn_touch_void(p_note text) RETURNS void
                 LANGUAGE sql VOLATILE AS $$ INSERT INTO touch_log(note) VALUES (p_note) $$;

                 CREATE FUNCTION fn_maybe_label(p_id bigint) RETURNS text
                 LANGUAGE sql STABLE AS $$
                     SELECT label FROM ledger_entry WHERE id = p_id
                 $$;

                 CREATE FUNCTION door_post_entry(
                     p_company_id bigint,
                     p_author_id bigint,
                     p_label text,
                     p_amount bigint
                 ) RETURNS TABLE (id bigint, label text, amount bigint)
                 LANGUAGE sql SECURITY DEFINER AS $$
                     INSERT INTO ledger_entry (company_id, author_id, label, amount)
                     VALUES (p_company_id, p_author_id, p_label, p_amount)
                     RETURNING ledger_entry.id, ledger_entry.label, ledger_entry.amount
                 $$;

                 CREATE FUNCTION public.door_list_entries(
                     p_company_id bigint,
                     p_author_id bigint
                 ) RETURNS TABLE (id bigint, label text, amount bigint)
                 LANGUAGE sql STABLE SECURITY DEFINER AS $$
                     SELECT e.id, e.label, e.amount
                     FROM ledger_entry e
                     WHERE e.company_id = p_company_id
                       AND (p_author_id IS NULL OR e.author_id = p_author_id)
                     ORDER BY e.id
                 $$;

                 CREATE FUNCTION door_find_one(
                     p_company_id bigint,
                     p_target_id bigint
                 ) RETURNS TABLE (id bigint, label text, amount bigint)
                 LANGUAGE sql STABLE SECURITY DEFINER AS $$
                     SELECT e.id, e.label, e.amount
                     FROM ledger_entry e
                     WHERE e.company_id = p_company_id AND e.id = p_target_id
                 $$;

                 CREATE FUNCTION door_check_secret(p_secret text) RETURNS boolean
                 LANGUAGE plpgsql SECURITY DEFINER AS $$
                 BEGIN
                     RAISE EXCEPTION 'rejected secret: %', p_secret;
                 END;
                 $$;",
            )
            .await?;

            let member = Member {
                company: CompanyId(7),
                user: UserId(10),
            };
            let colleague = Member {
                company: CompanyId(7),
                user: UserId(11),
            };
            let admin = CompanyAdmin {
                company: CompanyId(7),
                users: Every::new(),
            };

            // Reads function works on ReadOnly<'_, _>.
            let ro = db.read_only();
            let sum_on_ro = fn_add::call(&ro, 19, 23).await?;
            let maybe_none = fn_maybe_label::call(&ro, 9999).await?;

            // Void default-writes door executes on ConnectionMut.
            fn_touch_void::call(&db, "boot".to_owned()).await?;

            // Scoped write door posts rows under Member and colleague.
            let posted = door_post_entry::call_for(&db, &member, "rent".to_owned(), 500).await?;
            let _ = door_post_entry::call_for(&db, &colleague, "tax".to_owned(), 200).await?;

            let maybe_some = fn_maybe_label::call(&ro, posted.id).await?;

            // Scoped read door with Option<UserId>: Member binds 10, Admin (Every) binds NULL.
            let member_rows = door_list_entries::call_for(&ro, &member).await?;
            let admin_rows = door_list_entries::call_for(&ro, &admin).await?;

            // Required #[pgorm(scope)] UserId refuses Every<UserId> before sending SQL.
            let every_required_refused = matches!(
                door_post_entry::call_for(&db, &admin, "blocked".to_owned(), 1).await,
                Err(Error::Scope(ScopeError::Refused(_)))
            );

            // opt_row returns None on miss and Some on hit.
            let opt_row_missing = door_find_one::call_for(&ro, &member, 99999).await?;
            let opt_row_found = door_find_one::call_for(&ro, &member, posted.id).await?;

            // Wire pipelining via ReadBatch::call_function.
            let mut batch = ReadBatch::new();
            let h_sum = batch.call_function(fn_add::prepare(10, 32));
            let h_rows = batch.call_function(door_list_entries::prepare_for(&admin));
            let mut results = batch.execute(&ro).await?;
            let batched_sum_and_count = (results.take(h_sum)?, results.take(h_rows)?.len());

            // Redacted<T> argument is scrubbed from PostgreSQL error messages.
            let secret_val = "sk_live_ultra_secret_token_999";
            let err_text = door_check_secret::call(&db, Redacted::new(secret_val.to_owned()))
                .await
                .err()
                .map(|e| e.to_string())
                .unwrap_or_default();
            let redacted_error_scrubbed = !err_text.is_empty() && !err_text.contains(secret_val);

            // QueryBudget counts typed DB function executions.
            let budget = QueryBudget::new(Some(10), None, pgorm::metric::BudgetPolicy::Error);
            let budgeted = BudgetedConnection::new(&db, budget.clone());
            let _ = fn_add::call(&budgeted, 1, 2).await?;
            let budget_queries_counted = budget.report().total_queries();

            drop(db);
            ctx.delete().await;

            Ok::<_, Error>(Observed {
                sum_on_ro,
                maybe_none,
                maybe_some,
                posted_label: posted.label,
                member_rows_len: member_rows.len(),
                admin_rows_len: admin_rows.len(),
                every_required_refused,
                opt_row_missing_is_none: opt_row_missing.is_none(),
                opt_row_found_label: opt_row_found.map(|r| r.label),
                batched_sum_and_count,
                redacted_error_scrubbed,
                budget_queries_counted,
            })
        }
        .await
        .map_err(|err| err.to_string())
    }

    fn verify(res: Result<Observed, String>) -> Result<(), String> {
        let Observed {
            sum_on_ro,
            maybe_none,
            maybe_some,
            posted_label,
            member_rows_len,
            admin_rows_len,
            every_required_refused,
            opt_row_missing_is_none,
            opt_row_found_label,
            batched_sum_and_count,
            redacted_error_scrubbed,
            budget_queries_counted,
        } = res?;

        check_eq("sum_on_ro", sum_on_ro, 42)?;
        check_eq("maybe_none", maybe_none, None)?;
        check_eq("maybe_some", maybe_some.as_deref(), Some("rent"))?;
        check_eq("posted_label", posted_label.as_str(), "rent")?;
        check_eq("member_rows_len", member_rows_len, 1)?;
        check_eq("admin_rows_len", admin_rows_len, 2)?;
        check_eq("every_required_refused", every_required_refused, true)?;
        check_eq("opt_row_missing_is_none", opt_row_missing_is_none, true)?;
        check_eq(
            "opt_row_found_label",
            opt_row_found_label.as_deref(),
            Some("rent"),
        )?;
        check_eq("batched_sum_and_count", batched_sum_and_count, (42, 2))?;
        check_eq("redacted_error_scrubbed", redacted_error_scrubbed, true)?;
        check_eq("budget_queries_counted", budget_queries_counted, 1)?;
        Ok(())
    }

    verify(produce().await)
}

// [spec:pgorm:req:db-fn.turso/test]
#[cfg(feature = "turso")]
#[tokio::test]
async fn db_function_refuses_explicitly_on_turso() -> Result<(), String> {
    struct Observed {
        error_msg: String,
    }

    async fn produce() -> Result<Observed, String> {
        async {
            let config: pgorm::Config = ":memory:".parse().expect("valid native config");
            let pool = pgorm::connect(config);
            let conn = pool.get().await?;
            let err = fn_add::call(&conn, 1, 2)
                .await
                .err()
                .map(|e| e.to_string())
                .unwrap_or_default();
            Ok::<_, Error>(Observed { error_msg: err })
        }
        .await
        .map_err(|err| err.to_string())
    }

    fn verify(res: Result<Observed, String>) -> Result<(), String> {
        let Observed { error_msg } = res?;
        if !error_msg.contains("stored functions") {
            return Err(format!(
                "expected Turso stored-function refusal, got: {error_msg}"
            ));
        }
        Ok(())
    }

    verify(produce().await)
}
