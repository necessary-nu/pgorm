"""Tests for declarative ModelQuery.include (batched and lateral_json) in pgorm-python."""

import os
import unittest

import pgorm as p
from pgorm.models import Column, Model


class TenantId(p.Scope[int]):
    pass


class TreeIncludeTests(unittest.IsolatedAsyncioTestCase):
    def setUp(self) -> None:
        self.dsn = os.environ.get("PGORM_TEST_DSN") or os.environ.get("DATABASE_URL")
        if not self.dsn:
            self.skipTest("PGORM_TEST_DSN / DATABASE_URL not set")
        if self.dsn.rstrip("/").count("/") == 2:
            self.dsn = f"{self.dsn.rstrip('/')}/postgres"

    # [spec:pgorm:req:n-plus-one.tree.bindings/test]
    async def test_include_batched_lateral_json_and_validation(self):
        pool = await p.connect(self.dsn, max_size=2)
        ro_pool = await p.connect_read_only(self.dsn, max_size=2)
        schema = "pgorm_py_tree"
        try:
            await pool.batch_execute(
                f"DROP SCHEMA IF EXISTS {schema} CASCADE; CREATE SCHEMA {schema};"
                f"CREATE TABLE {schema}.orgs (id INT PRIMARY KEY, name TEXT NOT NULL);"
                f"CREATE TABLE {schema}.profiles (id INT PRIMARY KEY, org_id INT NOT NULL, bio TEXT NOT NULL);"
                f"CREATE TABLE {schema}.teams (id INT PRIMARY KEY, org_id INT NOT NULL, tenant_id INT NOT NULL, name TEXT NOT NULL);"
                f"CREATE TABLE {schema}.members (id INT PRIMARY KEY, team_id INT NOT NULL, rank INT NOT NULL, name TEXT NOT NULL);"
                f"CREATE TABLE {schema}.tags (id INT PRIMARY KEY, label TEXT NOT NULL);"
                f"CREATE TABLE {schema}.org_tags (org_id INT NOT NULL, tag_id INT NOT NULL, PRIMARY KEY (org_id, tag_id));"
                f"CREATE TABLE {schema}.secrets (id INT PRIMARY KEY, org_id INT NOT NULL, raw BYTEA NOT NULL, token TEXT NOT NULL);"
                f"INSERT INTO {schema}.orgs VALUES (1, 'Acme'), (2, 'Beta'), (3, 'Gamma');"
                f"INSERT INTO {schema}.profiles VALUES (10, 1, 'Acme bio');"
                f"INSERT INTO {schema}.teams VALUES (100, 1, 7, 'Core'), (101, 1, 7, 'Infra'), (102, 1, 8, 'OtherTenant'), (103, 2, 7, 'Web');"
                f"INSERT INTO {schema}.members VALUES (1, 100, 3, 'Alice'), (2, 100, 2, 'Bob'), (3, 100, 1, 'Carl'), (4, 101, 5, 'Dana'), (5, 103, 9, 'Eve');"
                f"INSERT INTO {schema}.tags VALUES (1, 'rust'), (2, 'pg'), (3, 'orm');"
                f"INSERT INTO {schema}.org_tags VALUES (1, 1), (1, 2), (2, 3);"
            )

            Org = Model(
                "orgs",
                {"id": Column("i32", primary_key=True), "name": Column("text")},
                schema=schema,
            )
            Profile = Model(
                "profiles",
                {"id": Column("i32", primary_key=True), "org_id": Column("i32"), "bio": Column("text")},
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
            Member = Model(
                "members",
                {
                    "id": Column("i32", primary_key=True),
                    "team_id": Column("i32"),
                    "rank": Column("i32"),
                    "name": Column("text"),
                },
                schema=schema,
            )
            Tag = Model(
                "tags",
                {"id": Column("i32", primary_key=True), "label": Column("text")},
                schema=schema,
            )
            OrgTag = Model(
                "org_tags",
                {"org_id": Column("i32", primary_key=True), "tag_id": Column("i32", primary_key=True)},
                schema=schema,
            )
            Secret = Model(
                "secrets",
                {
                    "id": Column("i32", primary_key=True),
                    "org_id": Column("i32"),
                    "raw": Column("bytes"),
                    "token": Column("text", redacted=True),
                },
                schema=schema,
            )

            org_profile = Org.has_one(Profile, from_="id", to="org_id")
            org_teams = Org.has_many(Team, from_="id", to="org_id")
            team_members = Team.has_many(Member, from_="id", to="team_id")
            org_to_ot = Org.has_many(OrgTag, from_="id", to="org_id")
            ot_to_tag = OrgTag.belongs_to(Tag, from_="tag_id", to="id")
            org_tags = Org.related(ot_to_tag, via=org_to_ot)
            org_linked_members = Org.linked(org_teams, team_members)
            org_secrets = Org.has_many(Secret, from_="id", to="org_id")

            cx7 = TenantId(7)

            def build_tree(strategy: str):
                return (
                    Org.find_for(cx7)
                    .order_by(Org.col("id").asc())
                    .limit(2)
                    .include(
                        {
                            "profile": org_profile,
                            "teams": {
                                "relation": org_teams,
                                "order_by": Team.col("id").asc(),
                                "include": {
                                    "top_members": {
                                        "relation": team_members,
                                        "order_by": Member.col("rank").desc(),
                                        "limit_per_parent": 2,
                                    }
                                },
                            },
                            "tags": {
                                "related": org_tags,
                                "order_by": Tag.col("id").asc(),
                            },
                            "all_members": {
                                "linked": org_linked_members,
                                "order_by": Member.col("id").asc(),
                            },
                        },
                        strategy=strategy,
                    )
                )

            # 1. Default batched strategy executes <= 1 + E queries on ReadOnlyPool.
            batched_budget = p.QueryBudget.record(max_queries=10, max_repeated_fingerprint=5)
            async with batched_budget.attach(ro_pool) as db:
                batched = await build_tree("batched").all(db)
            self.assertLessEqual(batched_budget.report().total_queries, 6)
            self.assertEqual([o["name"] for o in batched], ["Acme", "Beta"])
            self.assertEqual(batched[0]["profile"]["bio"], "Acme bio")
            self.assertIsNone(batched[1]["profile"])
            self.assertEqual([t["name"] for t in batched[0]["teams"]], ["Core", "Infra"])
            self.assertEqual(
                [m["name"] for m in batched[0]["teams"][0]["top_members"]],
                ["Alice", "Bob"],
            )
            self.assertEqual([t["label"] for t in batched[0]["tags"]], ["rust", "pg"])
            self.assertEqual([m["name"] for m in batched[1]["all_members"]], ["Eve"])

            # Empty root short-circuits child queries (only 1 root query runs).
            empty_budget = p.QueryBudget.record(max_queries=5, max_repeated_fingerprint=5)
            async with empty_budget.attach(ro_pool) as db:
                empty_res = await (
                    Org.find_for(cx7)
                    .where(Org.col("id").eq(999))
                    .include({"teams": org_teams})
                    .all(db)
                )
            self.assertEqual(empty_res, [])
            self.assertEqual(empty_budget.report().total_queries, 1)

            # 2. Opt-in lateral_json executes ONE single SQL query and matches batched output!
            lat_budget = p.QueryBudget.record(max_queries=2, max_repeated_fingerprint=2)
            async with lat_budget.attach(ro_pool) as db:
                lateral = await build_tree("lateral_json").all(db)
            self.assertEqual(lat_budget.report().total_queries, 1)
            self.assertEqual(lateral, batched)

            # 3. Construction-time refusals execute zero queries.
            with self.assertRaises(p.ConstructionError):
                Org.find().include({"teams": org_teams}, strategy="join")
            with self.assertRaises(TypeError):
                Org.find().include({"teams": org_teams}, strategy=123)  # type: ignore[arg-type]
            with self.assertRaises(p.ConstructionError):
                Org.find().include({})
            with self.assertRaises(p.ConstructionError):
                Org.find().include({"name": org_profile})
            with self.assertRaises(p.ConstructionError):
                Org.find().include({"members": team_members})
            with self.assertRaises(p.ConstructionError):
                Org.find().include({"teams": org_teams})  # Team is scoped!
            with self.assertRaises(p.ConstructionError):
                Org.find().include({"secrets": org_secrets}, strategy="lateral_json")
        finally:
            await pool.batch_execute(f"DROP SCHEMA IF EXISTS {schema} CASCADE;")
            await ro_pool.close()
            await pool.close()


if __name__ == "__main__":
    unittest.main()
