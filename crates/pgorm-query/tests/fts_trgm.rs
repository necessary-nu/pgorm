//! Rendering and binding tests for PostgreSQL FTS and `pg_trgm` helpers.

use pgorm_query::{tests_cfg::*, *};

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

#[test]
fn fts_and_pg_trgm_helpers_render_and_bind() -> Result<(), String> {
    struct Rendered {
        headline_full: (String, usize),
        headline_minimal: String,
        setweight_all: Vec<String>,
        named_configs: Vec<String>,
        trgm_funcs: Vec<String>,
        trgm_ops: Vec<String>,
    }

    fn produce() -> Rendered {
        let q = Func::websearch_to_tsquery_config("english", "rust postgres");
        let headline_full = Query::select()
            .expr(Func::ts_headline(
                Some(Expr::val("english").into()),
                Expr::col(Font::Name),
                q.clone(),
                Some(Expr::val("StartSel=[, StopSel=]").into()),
            ))
            .from(Font::Table)
            .build();

        let headline_minimal = Query::select()
            .expr(Func::ts_headline(None, Expr::col(Font::Name), q, None))
            .from(Font::Table)
            .to_string();

        let setweight_all = [TsWeight::A, TsWeight::B, TsWeight::C, TsWeight::D]
            .into_iter()
            .map(|w| {
                Query::select()
                    .expr(Func::setweight(
                        Func::to_tsvector_config("swedish", Expr::col(Font::Name)),
                        w,
                    ))
                    .from(Font::Table)
                    .to_string()
            })
            .collect();

        let named_configs = vec![
            Query::select()
                .expr(Func::to_tsvector_config("english", Expr::col(Font::Name)))
                .to_string(),
            Query::select()
                .expr(Func::plainto_tsquery_config("english", "rust"))
                .to_string(),
            Query::select()
                .expr(Func::phraseto_tsquery_config("english", "rust orm"))
                .to_string(),
            Query::select()
                .expr(Func::websearch_to_tsquery_config("english", "rust -sql"))
                .to_string(),
        ];

        let trgm_funcs = vec![
            Query::select()
                .expr(Func::similarity(Expr::col(Font::Name), "acme"))
                .to_string(),
            Query::select()
                .expr(Func::word_similarity("acme", Expr::col(Font::Name)))
                .to_string(),
            Query::select()
                .expr(Func::strict_word_similarity("acme", Expr::col(Font::Name)))
                .to_string(),
            Query::select()
                .expr(Func::show_trgm(Expr::col(Font::Name)))
                .to_string(),
        ];

        let trgm_ops = vec![
            Query::select()
                .expr(Expr::col(Font::Name).similarity("acme"))
                .to_string(),
            Query::select()
                .expr(Expr::val("acme").word_similarity(Expr::col(Font::Name)))
                .to_string(),
            Query::select()
                .expr(Expr::val("acme").strict_word_similarity(Expr::col(Font::Name)))
                .to_string(),
            Query::select()
                .expr(Expr::col(Font::Name).similarity_distance("acme"))
                .to_string(),
            Query::select()
                .expr(Expr::val("acme").word_similarity_distance(Expr::col(Font::Name)))
                .to_string(),
            Query::select()
                .expr(Expr::val("acme").strict_word_similarity_distance(Expr::col(Font::Name)))
                .to_string(),
        ];

        Rendered {
            headline_full: (headline_full.0, headline_full.1.0.len()),
            headline_minimal,
            setweight_all,
            named_configs,
            trgm_funcs,
            trgm_ops,
        }
    }

    fn verify(
        Rendered {
            headline_full,
            headline_minimal,
            setweight_all,
            named_configs,
            trgm_funcs,
            trgm_ops,
        }: Rendered,
    ) -> Result<(), String> {
        check_eq(
            "headline_full sql",
            headline_full.0.as_str(),
            r#"SELECT TS_HEADLINE(CAST($1::text AS regconfig), "name", WEBSEARCH_TO_TSQUERY(CAST($2::text AS regconfig), $3), $4) FROM "font""#,
        )?;
        check_eq("headline_full params", headline_full.1, 4)?;
        check_eq(
            "headline_minimal",
            headline_minimal.as_str(),
            r#"SELECT TS_HEADLINE("name", WEBSEARCH_TO_TSQUERY(CAST('english' AS regconfig), 'rust postgres')) FROM "font""#,
        )?;
        check_eq(
            "setweight A",
            setweight_all[0].as_str(),
            r#"SELECT SETWEIGHT(TO_TSVECTOR(CAST('swedish' AS regconfig), "name"), CAST('A' AS "char")) FROM "font""#,
        )?;
        check_eq(
            "setweight D",
            setweight_all[3].as_str(),
            r#"SELECT SETWEIGHT(TO_TSVECTOR(CAST('swedish' AS regconfig), "name"), CAST('D' AS "char")) FROM "font""#,
        )?;
        check_eq(
            "to_tsvector_config",
            named_configs[0].as_str(),
            r#"SELECT TO_TSVECTOR(CAST('english' AS regconfig), "name")"#,
        )?;
        check_eq(
            "plainto_tsquery_config",
            named_configs[1].as_str(),
            r#"SELECT PLAINTO_TSQUERY(CAST('english' AS regconfig), 'rust')"#,
        )?;
        check_eq(
            "phraseto_tsquery_config",
            named_configs[2].as_str(),
            r#"SELECT PHRASETO_TSQUERY(CAST('english' AS regconfig), 'rust orm')"#,
        )?;
        check_eq(
            "websearch_to_tsquery_config",
            named_configs[3].as_str(),
            r#"SELECT WEBSEARCH_TO_TSQUERY(CAST('english' AS regconfig), 'rust -sql')"#,
        )?;
        check_eq(
            "similarity fn",
            trgm_funcs[0].as_str(),
            r#"SELECT SIMILARITY("name", 'acme')"#,
        )?;
        check_eq(
            "word_similarity fn",
            trgm_funcs[1].as_str(),
            r#"SELECT WORD_SIMILARITY('acme', "name")"#,
        )?;
        check_eq(
            "strict_word_similarity fn",
            trgm_funcs[2].as_str(),
            r#"SELECT STRICT_WORD_SIMILARITY('acme', "name")"#,
        )?;
        check_eq(
            "show_trgm fn",
            trgm_funcs[3].as_str(),
            r#"SELECT SHOW_TRGM("name")"#,
        )?;
        check_eq("op %", trgm_ops[0].as_str(), r#"SELECT "name" % 'acme'"#)?;
        check_eq("op <%", trgm_ops[1].as_str(), r#"SELECT 'acme' <% "name""#)?;
        check_eq(
            "op <<%",
            trgm_ops[2].as_str(),
            r#"SELECT 'acme' <<% "name""#,
        )?;
        check_eq(
            "op <->",
            trgm_ops[3].as_str(),
            r#"SELECT "name" <-> 'acme'"#,
        )?;
        check_eq(
            "op <<->",
            trgm_ops[4].as_str(),
            r#"SELECT 'acme' <<-> "name""#,
        )?;
        check_eq(
            "op <<<->",
            trgm_ops[5].as_str(),
            r#"SELECT 'acme' <<<-> "name""#,
        )?;
        Ok(())
    }

    verify(produce())
}
