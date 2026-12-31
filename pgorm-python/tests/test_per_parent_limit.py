"""Tests for limit_per_parent and offset_per_parent on batched loaders."""

import os
import unittest

import pgorm as p
from pgorm.models import Column, Model


class TenantId(p.Scope[int]):
    pass


class PerParentLimitTests(unittest.IsolatedAsyncioTestCase):
    def setUp(self) -> None:
        self.dsn = os.environ.get("PGORM_TEST_DSN") or os.environ.get("DATABASE_URL")
        if not self.dsn:
            self.skipTest("PGORM_TEST_DSN / DATABASE_URL not set")
        if self.dsn.rstrip("/").count("/") == 2:
            self.dsn = f"{self.dsn.rstrip('/')}/postgres"

    # [spec:pgorm:req:n-plus-one.per-parent-limit.bindings/test]
    async def test_per_parent_slice_loaders_and_validation(self):
        pool = await p.connect(self.dsn, max_size=2)
        ro_pool = await p.connect_read_only(self.dsn, max_size=2)
        schema = "pgorm_py_per_parent"
        try:
            await pool.batch_execute(
                f"DROP SCHEMA IF EXISTS {schema} CASCADE; CREATE SCHEMA {schema};"
                f"CREATE TABLE {schema}.orgs (id INT PRIMARY KEY, name TEXT NOT NULL);"
                f"CREATE TABLE {schema}.teams (id INT PRIMARY KEY, org_id INT NOT NULL, tenant_id INT NOT NULL, name TEXT NOT NULL);"
                f"CREATE TABLE {schema}.posts (id INT PRIMARY KEY, org_id INT NOT NULL, team_id INT NOT NULL, score INT NOT NULL, title TEXT NOT NULL);"
                f"CREATE TABLE {schema}.tags (id INT PRIMARY KEY, name TEXT NOT NULL);"
                f"CREATE TABLE {schema}.org_tags (org_id INT NOT NULL, tag_id INT NOT NULL, PRIMARY KEY (org_id, tag_id));"
                f"INSERT INTO {schema}.orgs VALUES (1, 'Alpha'), (2, 'Beta'), (3, 'Empty');"
                f"INSERT INTO {schema}.teams VALUES (10, 1, 100, 'T1'), (11, 2, 100, 'T2'), (12, 1, 200, 'Other');"
                f"INSERT INTO {schema}.posts VALUES "
                f"(1, 1, 10, 50, 'a1'), (2, 1, 10, 40, 'a2'), (3, 1, 10, 30, 'a3'), (4, 1, 12, 99, 'other'),"
                f"(5, 2, 11, 20, 'b1'), (6, 2, 11, 10, 'b2');"
                f"INSERT INTO {schema}.tags VALUES (1, 't1'), (2, 't2'), (3, 't3');"
                f"INSERT INTO {schema}.org_tags VALUES (1, 1), (1, 2), (1, 3), (2, 2), (2, 3);"
            )

            Org = Model(
                "orgs",
                {"id": Column("i32", primary_key=True), "name": Column("text")},
                schema=schema,
            )
            Team = Model(
                "teams",
                {
                    "id": Column("i32", primary_key=True),
                    "org_id": Column("i32"),
                    "tenant_id": Column("i32", scope=TenantId),
                    "name": Column("text"),
                },
                schema=schema,
            )
            Post = Model(
                "posts",
                {
                    "id": Column("i32", primary_key=True),
                    "org_id": Column("i32"),
                    "team_id": Column("i32"),
                    "score": Column("i32"),
                    "title": Column("text"),
                },
                schema=schema,
            )
            Tag = Model(
                "tags",
                {"id": Column("i32", primary_key=True), "name": Column("text")},
                schema=schema,
            )
            OrgTag = Model(
                "org_tags",
                {"org_id": Column("i32", primary_key=True), "tag_id": Column("i32", primary_key=True)},
                schema=schema,
            )

            org_posts = Org.has_many(Post, from_="id", to="org_id")
            post_org = Post.belongs_to(Org, from_="org_id", to="id")
            org_to_ot = Org.has_many(OrgTag, from_="id", to="org_id")
            ot_to_tag = OrgTag.belongs_to(Tag, from_="tag_id", to="id")
            org_tags = Org.related(ot_to_tag, via=org_to_ot)
            org_teams = Org.has_many(Team, from_="id", to="org_id")
            team_posts = Team.has_many(Post, from_="id", to="team_id")
            org_linked_posts = Org.linked(org_teams, team_posts)

            budget = p.QueryBudget.record(max_queries=20, max_repeated_fingerprint=10)
            async with budget.attach(ro_pool) as db:
                orgs = await Org.find().order_by(Org.col("id").asc()).all(db)
                # Duplicate parent row to ensure DISTINCT ON deduplicates without multiplying children.
                duped_orgs = [orgs[0], orgs[1], orgs[0], orgs[2]]

                # 1. Relation.load with limit_per_parent + offset_per_parent.
                top2 = await org_posts.load(
                    db,
                    duped_orgs,
                    Post.find().where(Post.col("score").lt(90)).order_by(Post.col("score").desc()),
                    limit_per_parent=2,
                )
                self.assertEqual(
                    [[r["title"] for r in bucket] for bucket in top2],
                    [["a1", "a2"], ["b1", "b2"], ["a1", "a2"], []],
                )

                sliced = await org_posts.load_paired(
                    db,
                    orgs,
                    Post.find().where(Post.col("score").lt(90)).order_by(Post.col("score").desc()),
                    limit_per_parent=1,
                    offset_per_parent=1,
                )
                self.assertEqual(
                    [(o["name"], [r["title"] for r in ps]) for o, ps in sliced],
                    [("Alpha", ["a2"]), ("Beta", ["b2"]), ("Empty", [])],
                )

                # limit_per_parent=0 short-circuits with zero queries.
                q_before_zero = budget.report().total_queries
                self.assertEqual(
                    await org_posts.load(db, orgs, limit_per_parent=0),
                    [[], [], []],
                )
                self.assertEqual(budget.report().total_queries, q_before_zero)

                # 2. Related.attach with limit_per_parent & offset_per_parent.
                tagged = await org_tags.attach(
                    db,
                    orgs,
                    "top_tags",
                    Tag.find().order_by(Tag.col("id").desc()),
                    limit_per_parent=1,
                    offset_per_parent=1,
                )
                self.assertEqual(
                    [[t["name"] for t in o["top_tags"]] for o in tagged],
                    [["t2"], ["t2"], []],
                )

                # 3. Linked.load with scoped intermediate hop + limit_per_parent.
                cx100 = TenantId(100)
                linked_top = await org_linked_posts.load(
                    db,
                    orgs,
                    Post.find_for(cx100).order_by(Post.col("score").desc()),
                    limit_per_parent=1,
                )
                self.assertEqual(
                    [[r["title"] for r in bucket] for bucket in linked_top],
                    [["a1"], ["b1"], []],
                )

                # 4. Validation refusals execute zero queries.
                q_before_err = budget.report().total_queries
                with self.assertRaises(TypeError):
                    await org_posts.load(db, orgs, limit_per_parent=True)  # type: ignore[arg-type]
                with self.assertRaises(TypeError):
                    await org_posts.load(db, orgs, offset_per_parent="1")  # type: ignore[arg-type]
                with self.assertRaises(p.ConstructionError):
                    await org_posts.load(db, orgs, limit_per_parent=-1)
                with self.assertRaises(p.ConstructionError):
                    await org_posts.load(db, orgs, Post.find().limit(5), limit_per_parent=2)
                with self.assertRaises(p.ConstructionError):
                    await org_linked_posts.load(
                        db, orgs, Post.find_for(cx100).offset(1), offset_per_parent=1
                    )
                posts = await Post.find().limit(1).all(db)
                q_after_post = budget.report().total_queries
                self.assertEqual(q_after_post, q_before_err + 1)
                with self.assertRaises(p.ConstructionError):
                    await post_org.load(db, posts, limit_per_parent=1)
                self.assertEqual(budget.report().total_queries, q_after_post)
        finally:
            await pool.batch_execute(f"DROP SCHEMA IF EXISTS {schema} CASCADE;")
            await ro_pool.close()
            await pool.close()


if __name__ == "__main__":
    unittest.main()
