use pgorm::{Connection, Error, SelectGetableTuple, SelectorRaw, pgorm_query::*};

use crate::common::TestContext;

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

// [spec:pgorm:def:fts-trgm.query/test]
#[pgorm_macros::test]
async fn fts_headline_setweight_and_pg_trgm_live() -> Result<(), String> {
    struct Observed {
        headline: String,
        headline_no_opts: String,
        weighted_text: String,
        sim_score: f32,
        word_sim: f32,
        strict_word_sim: f32,
        trgm_count: usize,
        op_matches: (bool, bool, bool),
        op_distances: (f32, f32, f32),
    }

    async fn produce() -> Result<Observed, String> {
        async {
            let ctx = TestContext::new("fts_trgm_live").await;
            let db = ctx.db.get().await?;
            db.batch_execute("CREATE EXTENSION IF NOT EXISTS pg_trgm")
                .await?;

            let q = Func::websearch_to_tsquery_config("english", "rust postgresql");
            let headline_stmt = Query::select()
                .expr_as(
                    Func::ts_headline(
                        Some(Expr::val("english").into()),
                        Expr::val("Rust and PostgreSQL work well together"),
                        q.clone(),
                        Some(Expr::val("StartSel=[, StopSel=]").into()),
                    ),
                    Name::runtime("h"),
                )
                .to_owned();
            let (sql, values) = headline_stmt.build();
            let (headline,): (String,) =
                SelectorRaw::<SelectGetableTuple<_>>::into_tuple(&sql, values)
                    .one(&db)
                    .await?;

            let headline_min_stmt = Query::select()
                .expr_as(
                    Func::ts_headline(
                        None,
                        Expr::val("Rust and PostgreSQL"),
                        Func::plainto_tsquery_config("english", "rust"),
                        None,
                    ),
                    Name::runtime("h"),
                )
                .to_owned();
            let (sql, values) = headline_min_stmt.build();
            let (headline_no_opts,): (String,) =
                SelectorRaw::<SelectGetableTuple<_>>::into_tuple(&sql, values)
                    .one(&db)
                    .await?;

            let weight_stmt = Query::select()
                .expr_as(
                    Expr::expr(Func::setweight(
                        Func::to_tsvector_config("english", "invoice ledger"),
                        TsWeight::A,
                    ))
                    .cast_as_raw("text"),
                    Name::runtime("w"),
                )
                .to_owned();
            let (sql, values) = weight_stmt.build();
            let (weighted_text,): (String,) =
                SelectorRaw::<SelectGetableTuple<_>>::into_tuple(&sql, values)
                    .one(&db)
                    .await?;

            let trgm_stmt = Query::select()
                .expr_as(Func::similarity("acme corp", "acme"), Name::runtime("s"))
                .expr_as(
                    Func::word_similarity("acme", "acme corp"),
                    Name::runtime("ws"),
                )
                .expr_as(
                    Func::strict_word_similarity("acme", "acme corp"),
                    Name::runtime("sws"),
                )
                .to_owned();
            let (sql, values) = trgm_stmt.build();
            let (sim_score, word_sim, strict_word_sim): (f32, f32, f32) =
                SelectorRaw::<SelectGetableTuple<_>>::into_tuple(&sql, values)
                    .one(&db)
                    .await?;

            let show_stmt = Query::select()
                .expr_as(Func::show_trgm("acme"), Name::runtime("t"))
                .to_owned();
            let (sql, values) = show_stmt.build();
            let (trgms,): (Vec<String>,) =
                SelectorRaw::<SelectGetableTuple<_>>::into_tuple(&sql, values)
                    .one(&db)
                    .await?;

            let ops_stmt = Query::select()
                .expr_as(
                    Expr::val("acme corp").similarity("acme corp"),
                    Name::runtime("a"),
                )
                .expr_as(
                    Expr::val("acme").word_similarity("acme corp"),
                    Name::runtime("b"),
                )
                .expr_as(
                    Expr::val("acme").strict_word_similarity("acme corp"),
                    Name::runtime("c"),
                )
                .expr_as(
                    Expr::val("acme corp").similarity_distance("acme corp"),
                    Name::runtime("d"),
                )
                .expr_as(
                    Expr::val("acme").word_similarity_distance("acme corp"),
                    Name::runtime("e"),
                )
                .expr_as(
                    Expr::val("acme").strict_word_similarity_distance("acme corp"),
                    Name::runtime("f"),
                )
                .to_owned();
            let (sql, values) = ops_stmt.build();
            let (m1, m2, m3, d1, d2, d3): (bool, bool, bool, f32, f32, f32) =
                SelectorRaw::<SelectGetableTuple<_>>::into_tuple(&sql, values)
                    .one(&db)
                    .await?;

            // Also confirm phraseto_tsquery_config executes cleanly.
            let phrase_stmt = Query::select()
                .expr_as(
                    Expr::expr(Func::to_tsvector_config("english", "rust orm"))
                        .matches(Func::phraseto_tsquery_config("english", "rust orm")),
                    Name::runtime("ok"),
                )
                .to_owned();
            let (sql, values) = phrase_stmt.build();
            let (phrase_ok,): (bool,) =
                SelectorRaw::<SelectGetableTuple<_>>::into_tuple(&sql, values)
                    .one(&db)
                    .await?;
            if !phrase_ok {
                return Err(Error::Custom(
                    "phraseto_tsquery_config did not match".to_owned(),
                ));
            }

            drop(db);
            ctx.delete().await;

            Ok::<_, Error>(Observed {
                headline,
                headline_no_opts,
                weighted_text,
                sim_score,
                word_sim,
                strict_word_sim,
                trgm_count: trgms.len(),
                op_matches: (m1, m2, m3),
                op_distances: (d1, d2, d3),
            })
        }
        .await
        .map_err(|err| err.to_string())
    }

    fn verify(res: Result<Observed, String>) -> Result<(), String> {
        let Observed {
            headline,
            headline_no_opts,
            weighted_text,
            sim_score,
            word_sim,
            strict_word_sim,
            trgm_count,
            op_matches,
            op_distances,
        } = res?;

        if !headline.contains("[Rust]") || !headline.contains("[PostgreSQL]") {
            return Err(format!("unexpected headline: {headline}"));
        }
        if !headline_no_opts.contains("<b>Rust</b>") {
            return Err(format!("unexpected default headline: {headline_no_opts}"));
        }
        if !weighted_text.contains("1A") || !weighted_text.contains("2A") {
            return Err(format!("expected weight A positions in {weighted_text}"));
        }
        if sim_score <= 0.0 || word_sim < 0.9 || strict_word_sim < 0.9 {
            return Err(format!(
                "unexpected pg_trgm scores: sim={sim_score}, ws={word_sim}, sws={strict_word_sim}"
            ));
        }
        if trgm_count == 0 {
            return Err("show_trgm returned no trigrams".to_owned());
        }
        check_eq("trgm operator matches", op_matches, (true, true, true))?;
        if op_distances.0 > 0.01 || op_distances.1 > 0.01 || op_distances.2 > 0.01 {
            return Err(format!(
                "expected near-zero distances, got {op_distances:?}"
            ));
        }
        Ok(())
    }

    verify(produce().await)
}
