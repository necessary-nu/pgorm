use crate::{ActiveModel, ConnectionMut, DeleteMany, DeleteOne, Entity, error::*};
use pgorm_driver::types::ToSql;
use pgorm_query::DeleteStatement;

use super::ValueHolder;

// [spec:pgorm:req:read-only.writes]    every delete terminal takes a connection that may write
impl<A> DeleteOne<A>
where
    A: ActiveModel,
{
    /// Execute the delete and report how many rows it removed.
    // [spec:pgorm:sem:exec.crud.delete+1]
    // [spec:pgorm:req:exec.crud.exec-vocabulary+2]
    #[doc(alias = "DeleteResult")]
    pub async fn exec<C>(self, db: &C) -> Result<u64, Error>
    where
        C: ConnectionMut,
    {
        self.refusal()?;
        exec_delete::<A::Entity, _>(self.query, db).await
    }
}

impl<E> DeleteMany<E>
where
    E: Entity,
{
    /// Execute the delete and report how many rows it removed.
    // [spec:pgorm:sem:exec.crud.delete+1]
    // [spec:pgorm:req:exec.crud.exec-vocabulary+2]
    #[doc(alias = "DeleteResult")]
    pub async fn exec<C>(self, db: &C) -> Result<u64, Error>
    where
        C: ConnectionMut,
    {
        self.refusal()?;
        exec_delete::<E, _>(self.query, db).await
    }
}

// [spec:pgorm:sem:exec.crud.delete+1]
async fn exec_delete<E, C>(query: DeleteStatement, db: &C) -> Result<u64, Error>
where
    E: Entity,
    C: ConnectionMut,
{
    let (stmt, values) = query.build();
    let values = values.into_iter().map(ValueHolder).collect::<Vec<_>>();
    let masked = crate::redacted::masked_columns::<E>();
    #[cfg(feature = "turso")]
    let text = &crate::database::ValueSql::new(&stmt, &values);
    #[cfg(not(feature = "turso"))]
    let text = stmt.as_str();
    let stmt = crate::database::ScrubbedSql::new(text, &values, &masked);
    let values = values
        .iter()
        .map(|x| x as _)
        .collect::<Vec<&(dyn ToSql + Sync)>>();

    db.execute(&stmt, &values).await
}
