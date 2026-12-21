# Personal data

The Rust guide's [Personal data](../../docs/guide/25-personal-data.md)
chapter declares a program's personal and classified data once, as subjects,
recipients, activities and their gates, holds, a classification scheme and
categories; lists its entities in an inventory; freezes the layer the
inventory generates into a migration and holds it to the declarations with a
drift test; verifies a database against it; and exports and erases one
person's data, plain and under a context.

The JavaScript package has none of it yet. A declared model has no way to
name a field's category or say whose a row is, so no inventory, layer, export
or erasure reaches it from JavaScript; that arrives with the JavaScript
change that declares personal data, and this chapter will teach it then.
Until it does, a program can call the database functions a Rust program's
frozen layer created, `pgorm_personal.export_<subject>` and
`erase_<subject>`, as any other SQL function, through [raw
SQL](10-raw-sql.md): they are the same functions the Rust API calls, under
the same function security, though nothing on the JavaScript side then checks
the layer's digest before the call.

pgorm supplies an inventory of personal data and the mechanics to act on it,
and does not make an application compliant with any law or standard; the
Rust chapter's [What stays outside
pgorm](../../docs/guide/25-personal-data.md#what-stays-outside-pgorm) holds
for every binding.
