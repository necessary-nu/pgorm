"""Tests for find_by_ids, Linked.load, load_paired, and attach in pgorm-python."""

import os
import unittest

import pgorm as p
from pgorm.models import Column, Model


class TenantId(p.Scope[int]):
    pass


class BatchPrimitivesTests(unittest.IsolatedAsyncioTestCase):
    def setUp(self) -> None:
        self.dsn = os.environ.get("PGORM_TEST_DSN") or os.environ.get("DATABASE_URL")
        if not self.dsn:
            self.skipTest("PGORM_TEST_DSN / DATABASE_URL not set")
        if self.dsn.rstrip("/").count("/") == 2:
            self.dsn = f"{self.dsn.rstrip('/')}/postgres"

    # [spec:pgorm:req:n-plus-one.batch-primitives.bindings/test]
    async def test_batch_lookup_linked_and_attach(self):
        pool = await p.connect(self.dsn, max_size=2)
        ro_pool = await p.connect_read_only(self.dsn, max_size=2)
        schema = "pgorm_py_batch_prim"
        try:
            await pool.batch_execute(
                f"DROP SCHEMA IF EXISTS {schema} CASCADE; CREATE SCHEMA {schema};"
                f"CREATE TABLE {schema}.orgs (id INT PRIMARY KEY, name TEXT NOT NULL);"
                f"CREATE TABLE {schema}.teams (id INT PRIMARY KEY, org_id INT NOT NULL, tenant_id INT NOT NULL, name TEXT NOT NULL);"
                f"CREATE TABLE {schema}.members (id INT PRIMARY KEY, team_id INT NOT NULL, name TEXT NOT NULL);"
                f"CREATE TABLE {schema}.tags (id INT PRIMARY KEY, label TEXT NOT NULL);"
                f"CREATE TABLE {schema}.member_tags (member_id INT NOT NULL, tag_id INT NOT NULL, PRIMARY KEY (member_id, tag_id));"
                f"CREATE TABLE {schema}.memberships (tenant_id INT NOT NULL, user_id INT NOT NULL, role TEXT NOT NULL, PRIMARY KEY (tenant_id, user_id));"
                f"INSERT INTO {schema}.orgs VALUES (1, 'Acme'), (2, 'Beta'), (3, 'Empty');"
                f"INSERT INTO {schema}.teams VALUES (10, 1, 100, 'Core'), (11, 1, 200, 'OtherTenant'), (12, 2, 100, 'Web');"
                f"INSERT INTO {schema}.members VALUES (100, 10, 'Alice'), (101, 10, 'Bob'), (102, 11, 'Eve'), (103, 12, 'Cara');"
                f"INSERT INTO {schema}.tags VALUES (1, 'rust'), (2, 'sql');"
                f"INSERT INTO {schema}.member_tags VALUES (100, 1), (100, 2), (101, 1);"
                f"INSERT INTO {schema}.memberships VALUES (100, 1, 'admin'), (100, 2, 'viewer'), (200, 1, 'owner');"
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
            Member = Model(
                "members",
                {"id": Column("i32", primary_key=True), "team_id": Column("i32"), "name": Column("text")},
                schema=schema,
            )
            Tag = Model(
                "tags",
                {"id": Column("i32", primary_key=True), "label": Column("text")},
                schema=schema,
            )
            MemberTag = Model(
                "member_tags",
                {
                    "member_id": Column("i32", primary_key=True),
                    "tag_id": Column("i32", primary_key=True),
                },
                schema=schema,
            )
            Membership = Model(
                "memberships",
                {
                    "tenant_id": Column("i32", primary_key=True, scope=TenantId),
                    "user_id": Column("i32", primary_key=True),
                    "role": Column("text"),
                },
                schema=schema,
            )

            org_teams = Org.has_many(Team, from_="id", to="org_id")
            team_members = Team.has_many(Member, from_="id", to="team_id")
            member_team = Member.belongs_to(Team, from_="team_id", to="id")
            member_to_mt = Member.has_many(MemberTag, from_="id", to="member_id")
            mt_to_tag = MemberTag.belongs_to(Tag, from_="tag_id", to="id")
            member_tags = Member.related(mt_to_tag, via=member_to_mt)
            org_to_members = Org.linked(org_teams, team_members)

            # 1. find_by_ids unary PK: empty short-circuit (0 queries), filtered, aligned with dupes & missing.
            budget = p.QueryBudget.record(max_queries=20, max_repeated_fingerprint=10)
            async with budget.attach(ro_pool) as db:
                self.assertEqual(await Org.find_by_ids(db, []), [])
                self.assertEqual(budget.report().total_queries, 0)

                found = await Org.find_by_ids(db, [2, 1, 2, 99])
                self.assertEqual({r["id"] for r in found}, {1, 2})
                self.assertEqual(budget.report().total_queries, 1)

                aligned = await Org.find_by_ids(db, [2, 99, 1, 2], aligned=True)
                self.assertEqual(len(aligned), 4)
                self.assertEqual([r["name"] if r is not None else None for r in aligned], ["Beta", None, "Acme", "Beta"])

                # 2. Composite PK + Scoped model enforcement.
                cx100 = TenantId(100)
                with self.assertRaises(p.ConstructionError):
                    await Membership.find_by_ids(db, [])  # type: ignore[misc]
                self.assertEqual(await Membership.find_by_ids_for(cx100, db, []), [])

                comp = await Membership.find_by_ids_for(
                    cx100,
                    db,
                    [(100, 2), {"tenant_id": 200, "user_id": 1}, (100, 1)],
                    aligned=True,
                )
                self.assertEqual([r["role"] if r is not None else None for r in comp], ["viewer", None, "admin"])

                # 3. Linked.load with scoped intermediate hop + empty short-circuit.
                orgs = await Org.find().order_by(Org.col("id").asc()).all(db)
                with self.assertRaises(p.ConstructionError):
                    await org_to_members.load(db, orgs)

                before_empty = budget.report().total_queries
                self.assertEqual(
                    await org_to_members.load(db, [], Member.find_for(cx100)),
                    [],
                )
                self.assertEqual(budget.report().total_queries, before_empty)

                before_linked = budget.report().total_queries
                linked_members = await org_to_members.load(
                    db,
                    orgs,
                    Member.find_for(cx100).order_by(Member.col("id").asc()),
                )
                self.assertEqual(budget.report().total_queries, before_linked + 1)
                self.assertEqual(
                    [[m["name"] for m in bucket] for bucket in linked_members],
                    [["Alice", "Bob"], ["Cara"], []],
                )

                # 4. load_paired & attach on Linked, Related, and Relation without mutating inputs.
                paired_linked = await org_to_members.load_paired(
                    db, orgs, Member.find_for(cx100).order_by(Member.col("id").asc())
                )
                self.assertEqual(
                    [(org["name"], [m["name"] for m in ms]) for org, ms in paired_linked],
                    [("Acme", ["Alice", "Bob"]), ("Beta", ["Cara"]), ("Empty", [])],
                )

                attached_orgs = await org_to_members.attach(
                    db, orgs, "members", Member.find_for(cx100).order_by(Member.col("id").asc())
                )
                self.assertEqual([o["members"] for o in attached_orgs], linked_members)
                self.assertTrue(all("members" not in o for o in orgs))

                members = await Member.find().order_by(Member.col("id").asc()).all(db)
                attached_tags = await member_tags.attach(
                    db, members, "tags", Tag.find().order_by(Tag.col("id").asc())
                )
                self.assertEqual(
                    [[t["label"] for t in m["tags"]] for m in attached_tags],
                    [["rust", "sql"], ["rust"], [], []],
                )
                self.assertTrue(all("tags" not in m for m in members))

                paired_to_one = await member_team.load_paired(
                    db, members[:2], Team.find_for(cx100)
                )
                self.assertEqual(
                    [(m["name"], t["name"] if t is not None else None) for m, t in paired_to_one],
                    [("Alice", "Core"), ("Bob", "Core")],
                )
                attached_team = await member_team.attach(db, members[:2], "team", Team.find_for(cx100))
                self.assertEqual([m["team"]["name"] for m in attached_team], ["Core", "Core"])
                self.assertTrue(all("team" not in m for m in members[:2]))

                # Invalid arguments rejected before hitting the database.
                q_before = budget.report().total_queries
                with self.assertRaises(TypeError):
                    await Org.find_by_ids(db, [1], aligned="yes")  # type: ignore[arg-type]
                with self.assertRaises(p.ConstructionError):
                    await org_to_members.attach(db, orgs, "")
                with self.assertRaises(TypeError):
                    await org_to_members.attach(db, orgs, 123)  # type: ignore[arg-type]
                self.assertEqual(budget.report().total_queries, q_before)
        finally:
            await pool.batch_execute(f"DROP SCHEMA IF EXISTS {schema} CASCADE;")
            await ro_pool.close()
            await pool.close()


if __name__ == "__main__":
    unittest.main()
