use crate::{
    Condition, ConditionExpression, ConditionType, IntoCondition, JoinKind, JoinOn, JoinType,
    SelectStatement,
};

impl SelectStatement {
    /// The accumulated `WHERE` condition, when at least one predicate was
    /// added.
    pub fn where_condition(&self) -> Option<&Condition> {
        self.r#where
            .contents
            .as_ref()
            .filter(|cond| !cond.conditions.is_empty())
    }

    /// Whether any join in this statement can nullify rows from the `FROM`
    /// relation (`RIGHT JOIN` or `FULL OUTER JOIN`).
    pub fn has_nullifying_outer_join(&self) -> bool {
        self.join.iter().any(|join| {
            matches!(
                join.join,
                JoinKind::Qualified(JoinType::RightJoin | JoinType::FullOuterJoin, _)
            )
        })
    }

    /// Conjoin `condition` onto the `ON` clause of the `LEFT JOIN` whose
    /// effective qualifier matches `qualifier`, skipping any conjunct already
    /// present in that `ON` clause. Returns `true` when such a join was found.
    pub fn and_left_join_on_by_qualifier<C>(&mut self, qualifier: &str, condition: C) -> bool
    where
        C: IntoCondition,
    {
        for join in &mut self.join {
            if join.table.qualifier().to_string() != qualifier {
                continue;
            }
            if let JoinKind::Qualified(JoinType::LeftJoin, JoinOn::Condition(holder)) =
                &mut join.join
            {
                let addition = condition.into_condition();
                let mut push_if_new = |mut item: ConditionExpression| {
                    if let ConditionExpression::Condition(ref mut c) = item
                        && c.conditions.len() == 1
                        && !c.negate
                    {
                        item = c.conditions.pop().unwrap();
                    }
                    if !holder.contains_conjunct(&item) {
                        holder.add_condition(Condition::all().add(item));
                    }
                };
                if addition.condition_type == ConditionType::All && !addition.negate {
                    for item in addition.conditions {
                        push_if_new(item);
                    }
                } else {
                    push_if_new(ConditionExpression::Condition(addition));
                }
                return true;
            }
        }
        false
    }
}
