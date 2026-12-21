//! How the layer writes names and values into its text: every identifier
//! quoted, every value a literal.

/// `name` as a quoted identifier, its quotes doubled.
pub(super) fn ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

pub(super) fn qualified(schema: &str, name: &str) -> String {
    format!("{}.{}", ident(schema), ident(name))
}

/// `text` as a string literal, its quotes doubled, and written `E'..'` with
/// its backslashes doubled where it holds one, so it reads the same whether
/// or not the server's `standard_conforming_strings` is on.
pub(super) fn literal(text: &str) -> String {
    let quoted = text.replace('\'', "''");
    match quoted.contains('\\') {
        true => format!("E'{}'", quoted.replace('\\', "\\\\")),
        false => format!("'{quoted}'"),
    }
}

pub(super) fn text_array<S: AsRef<str>>(items: &[S]) -> String {
    match items.is_empty() {
        true => "'{}'::text[]".to_owned(),
        false => {
            let items: Vec<String> = items.iter().map(|item| literal(item.as_ref())).collect();
            format!("ARRAY[{}]::text[]", items.join(", "))
        }
    }
}

/// `text` as a literal, or `NULL`.
pub(super) fn nullable(text: Option<&str>) -> String {
    text.map_or_else(|| "NULL".to_owned(), literal)
}

/// `body` dollar-quoted under the first tag of `$pgorm$`, `$pgorm1$`, ..
/// that it does not hold, so no text a declaration gives can end it.
pub(super) fn dollar_quoted(body: &str) -> String {
    let mut tag = "$pgorm$".to_owned();
    let mut n = 0;
    while body.contains(&tag) {
        n += 1;
        tag = format!("$pgorm{n}$");
    }
    format!("{tag}\n{body}{tag}")
}

/// `conditions` joined by `AND`, each once, `TRUE` for none.
pub(super) fn all_of(conditions: &[String]) -> String {
    joined(conditions, " AND ", "TRUE")
}

/// `conditions` joined by `OR`, each once, `FALSE` for none.
pub(super) fn any_of(conditions: &[String]) -> String {
    joined(conditions, " OR ", "FALSE")
}

fn joined(conditions: &[String], by: &str, none: &str) -> String {
    let mut once: Vec<&String> = Vec::new();
    for condition in conditions {
        if !once.contains(&condition) {
            once.push(condition);
        }
    }
    match once.as_slice() {
        [] => none.to_owned(),
        [one] => (*one).clone(),
        many => many
            .iter()
            .map(|condition| format!("({condition})"))
            .collect::<Vec<_>>()
            .join(by),
    }
}

/// `pieces`, each a `jsonb` array, concatenated, `'[]'::jsonb` for none.
pub(super) fn arrays(pieces: &[String]) -> String {
    match pieces {
        [] => "'[]'::jsonb".to_owned(),
        many => many.join(" || "),
    }
}
