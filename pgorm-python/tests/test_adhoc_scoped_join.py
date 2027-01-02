"""Live PostgreSQL 19 verification of ad-hoc scoped ModelQuery entity joins."""

import os
import unittest
from dataclasses import dataclass

import pgorm

DSN = os.environ.get("PGORM_TEST_DSN")

CompanyId = pgorm.scope("company_id", pgorm.DataType.big_integer())
UserId = pgorm.scope("user_id", pgorm.DataType.big_integer())


@dataclass(frozen=True)
class CompanyRow:
    id: int
    name: str


@dataclass(frozen=True)
class NoteRow:
    id: int
    company_id: int
    author_id: int
    body: str


Company = pgorm.model(
    "adhoc_company",
    CompanyRow,
    columns={
        "id": pgorm.Column(pgorm.DataType.big_integer(), primary_key=True, scope=CompanyId),
        "name": pgorm.Column(pgorm.DataType.text()),
    },
)

Note = pgorm.model(
    "adhoc_note",
    NoteRow,
    columns={
        "id": pgorm.Column(pgorm.DataType.big_integer(), primary_key=True),
        "company_id": pgorm.Column(pgorm.DataType.big_integer(), scope=CompanyId),
        "author_id": pgorm.Column(pgorm.DataType.big_integer(), scope=UserId),
        "body": pgorm.Column(pgorm.DataType.text()),
    },
)

UnscopedTag = pgorm.model(
    "adhoc_tag",
    CompanyRow,
    columns={
        "id": pgorm.Column(pgorm.DataType.big_integer(), primary_key=True),
        "name": pgorm.Column(pgorm.DataType.text()),
    },
)


# [spec:pgorm:req:adhoc-scoped-join.bindings/test]
class AdhocScopedJoinBindingsTests(unittest.IsolatedAsyncioTestCase):
    async def test_adhoc_scoped_entity_joins_live(self) -> None:
        if not DSN:
            self.skipTest("PGORM_TEST_DSN not set")

        # Unscoped join of a scoped model is refused before any SQL is sent.
        with self.assertRaises(pgorm.ConstructionError):
            UnscopedTag.find().inner_join_entity(
                Note,
                UnscopedTag.col("id").eq(Note.col("company_id")),
            )

        async with await pgorm.connect(DSN) as pool:
            await pool.batch_execute(
                """
                DROP TABLE IF EXISTS adhoc_note, adhoc_company, adhoc_tag;
                CREATE TABLE adhoc_company (id bigint PRIMARY KEY, name text NOT NULL);
                CREATE TABLE adhoc_note (
                    id bigint PRIMARY KEY,
                    company_id bigint NOT NULL,
                    author_id bigint NOT NULL,
                    body text NOT NULL
                );
                INSERT INTO adhoc_company VALUES (1, 'Acme'), (2, 'Globex');
                INSERT INTO adhoc_note VALUES
                    (1, 1, 10, 'mine'),
                    (2, 1, 11, 'colleague'),
                    (3, 2, 20, 'other');
                """
            )
            member = {CompanyId: 1, UserId: 10}
            admin = {CompanyId: 1, UserId: pgorm.Every(UserId)}

            member_rows = await (
                Company.find_for(member)
                .inner_join_entity(Note, Company.col("id").eq(Note.col("company_id")))
                .all(pool)
            )
            self.assertEqual(len(member_rows), 1)

            admin_rows = await (
                Company.find_for(admin)
                .inner_join_entity(
                    Note,
                    Company.col("id").eq(pgorm.col("company_id", table="n")),
                    alias="n",
                )
                .all(pool)
            )
            self.assertEqual(len(admin_rows), 2)

            left_rows = await (
                Company.find_for({CompanyId: 1, UserId: 999})
                .left_join_entity(Note, Company.col("id").eq(Note.col("company_id")))
                .all(pool)
            )
            self.assertEqual([r.name for r in left_rows], ["Acme"])
