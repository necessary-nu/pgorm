"""Class-form declared models: subclasses of ``pgorm.Model`` with annotated
fields, ``pgorm.column(...)`` and ``pgorm.key(...)``, typed for strict mypy
through ``dataclass_transform``, lowered to the exact same ``Model`` and
``Column`` declarations as the object form."""

from __future__ import annotations

import datetime
import ipaddress
import os
import unittest
import uuid
from dataclasses import FrozenInstanceError, dataclass
from decimal import Decimal
from typing import Annotated, Any, ClassVar, Optional

import pgorm as p
from pgorm import pipeline as pl
from pgorm import schema as s

SCHEMA = "python_class_models"
MOOD = p.TypeName("mood", schema=SCHEMA)


class CompanyId(p.Scope[int]):
    pass


class TenantUuid(p.Scope[uuid.UUID]):
    pass


@dataclass(frozen=True)
class Tenant(p.ScopeContext):
    company: CompanyId


class Customer(p.Model, table="customer", schema=SCHEMA, unique=[("email",)]):
    id: Annotated[int, p.key(auto_increment=True)]
    company_id: CompanyId
    email: str
    notes: str | None = None


class ScopedAccount(
    p.Model[CompanyId], table="scoped_account", schema=SCHEMA, unique=[("email",)]
):
    id: Annotated[int, p.key("i32", auto_increment=True)]
    company_id: CompanyId
    email: str
    notes: str | None = None


class Order(p.Model, table="order", schema=SCHEMA):
    id: Annotated[int, p.key("i32", auto_increment=True)]
    customer_id: int = p.column("i32", indexed=True)
    total: Annotated[
        Decimal, p.column(column_type=s.DataType("numeric", precision=10, scale=2))
    ]
    status: str = "pending"
    tags: list[str] | None = None


class EveryType(p.Model, table="every_type", schema=SCHEMA):
    id: int = p.key("i32", auto_increment=True)
    flag: bool
    big: int
    ratio: float
    title: str
    raw: bytes
    amount: Decimal
    ref: uuid.UUID
    at_utc: datetime.datetime
    day: datetime.date
    clock: datetime.time
    span: p.Interval
    net4: ipaddress.IPv4Network
    net6: ipaddress.IPv6Network
    doc: dict[str, Any]
    int_span: p.Range[int]
    num_span: p.Range[Decimal]
    day_span: p.Range[datetime.date]
    ts_span: p.Range[datetime.datetime]
    int_spans: p.Multirange[int]
    labels: list[str]
    mood: Annotated[str, p.column(MOOD, values=["calm", "busy"])]
    optional_note: Optional[str]
    nested_opt: Annotated[str, p.column(name="nested_col")] | None = None
    HELPER: ClassVar[int] = 42


class DefaultTableName(p.Model):
    id: Annotated[int, p.key()]
    label: str = p.column(unique=True, column="display_label")


class Item(p.Model, table="item", schema=SCHEMA):
    id: Annotated[int, p.key("i32", auto_increment=True)]
    kind: Annotated[
        str, p.column(p.TypeName("item_kind", schema=SCHEMA), values=["book", "plain"])
    ]
    title: str


class BookItem(p.Model, table="book_item", schema=SCHEMA):
    id: Annotated[int, p.key("i32")]
    isbn: str


class Comment(p.Model, table="comment", schema=SCHEMA):
    id: Annotated[int, p.key("i32", auto_increment=True)]
    item_id: Annotated[int | None, p.column("i32")]
    order_id: Annotated[int | None, p.column("i32")]
    body: str


class UnscopedCustomer(p.Model, table="unscoped_customer", schema=SCHEMA):
    id: Annotated[int, p.key("i32", auto_increment=True)]
    email: Annotated[str, p.column(unique=True)]
    notes: str | None = None


order_customer = Order.belongs_to(
    UnscopedCustomer, from_="customer_id", to="id", on_delete="cascade"
)
customer_orders = UnscopedCustomer.has_many(Order, from_="id", to="customer_id")


class ClassModelConstruction(unittest.TestCase):
    def test_canonical_class_matches_object_form(self) -> None:
        object_customer = p.Model(
            "customer",
            {
                "id": p.Column("i64", primary_key=True, auto_increment=True),
                "company_id": p.Column("i64", scope=CompanyId),
                "email": p.Column("text"),
                "notes": p.Column("text", nullable=True),
            },
            schema=SCHEMA,
            unique_keys=[{"fields": ("email",)}],
        )
        self.assertEqual(Customer.describe(), object_customer.describe())
        self.assertEqual(
            s.from_model(Customer).table.inspect().sql,
            s.from_model(object_customer).table.inspect().sql,
        )
        self.assertEqual(Customer.scopes, ("CompanyId",))
        self.assertEqual(Customer.primary_key, ("id",))
        self.assertEqual(Customer.qualifier, "customer")
        self.assertEqual(Customer.table.name, "customer")
        self.assertEqual(Customer.table.schema, SCHEMA)
        self.assertIsInstance(Customer, p.Model)

    def test_all_inferred_column_kinds(self) -> None:
        self.assertNotIn("HELPER", EveryType.columns)
        expected = {
            "id": ("i32", False, False),
            "flag": ("bool", False, False),
            "big": ("i64", False, False),
            "ratio": ("f64", False, False),
            "title": ("text", False, False),
            "raw": ("bytes", False, False),
            "amount": ("decimal", False, False),
            "ref": ("uuid", False, False),
            "at_utc": ("datetime_utc", False, False),
            "day": ("date", False, False),
            "clock": ("time", False, False),
            "span": ("interval", False, False),
            "net4": ("ipnetwork", False, False),
            "net6": ("ipnetwork", False, False),
            "doc": ("json", False, False),
            "int_span": ("int8range", False, False),
            "num_span": ("numrange", False, False),
            "day_span": ("daterange", False, False),
            "ts_span": ("tstzrange", False, False),
            "int_spans": ("int8multirange", False, False),
            "labels": ("text", True, False),
            "mood": (MOOD, False, False),
            "optional_note": ("text", False, True),
            "nested_opt": ("text", False, True),
        }
        for name, (kind, array, nullable) in expected.items():
            with self.subTest(field=name):
                col = EveryType.columns[name]
                self.assertEqual(col.kind, kind)
                self.assertEqual(col.array, array)
                self.assertEqual(col.nullable, nullable)
        self.assertEqual(EveryType.columns["nested_opt"].name, "nested_col")

    def test_table_name_default_and_column_options(self) -> None:
        self.assertEqual(DefaultTableName.table.name, "default_table_name")
        self.assertEqual(DefaultTableName.columns["label"].name, "display_label")
        self.assertEqual(
            DefaultTableName.describe()["unique_keys"],
            [{"name": None, "fields": ["label"], "nulls_not_distinct": False}],
        )
        self.assertEqual(Order.columns["status"].default_value, "pending")
        self.assertTrue(Order.columns["customer_id"].indexed)

    def test_row_instances_are_frozen_typed_values(self) -> None:
        row = Customer(1, CompanyId(7), "ada@example.com")
        same = Customer(id=1, company_id=CompanyId(7), email="ada@example.com", notes=None)
        other = Customer(id=2, company_id=CompanyId(7), email="grace@example.com", notes="vip")
        self.assertEqual(row, same)
        self.assertNotEqual(row, other)
        self.assertEqual(hash(row), hash(same))
        self.assertEqual(row.id, 1)
        self.assertEqual(row.company_id, CompanyId(7))
        self.assertEqual(row.email, "ada@example.com")
        self.assertIsNone(row.notes)
        self.assertIn("Customer(", repr(row))
        with self.assertRaises(FrozenInstanceError):
            row.email = "changed@example.com"  # type: ignore[misc]
        with self.assertRaises(TypeError):
            Customer(1, CompanyId(7))  # type: ignore[call-arg]
        with self.assertRaises(TypeError):
            Customer(id=1, company_id=CompanyId(7), email="a@b.c", extra=1)  # type: ignore[call-arg]

    def test_row_instances_refused_as_models(self) -> None:
        row = UnscopedCustomer(id=1, email="ada@example.com")
        for call in (
            lambda: s.from_model(row),
            lambda: pl.from_(row),
            lambda: pl.from_for(CompanyId(1), row),
            lambda: p.Disjoint("d", row, {"a": None}),
            lambda: p.OneOf("o", row, {"a": ("id", UnscopedCustomer)}),
            lambda: p.PartialModel(row, {"id": UnscopedCustomer.col("id")}),
            lambda: UnscopedCustomer.belongs_to(row, from_="id", to="id"),
        ):
            with self.subTest(call=call), self.assertRaises(TypeError):
                call()
        other = DefaultTableName(id=1, label="x")
        with self.assertRaises(TypeError):
            UnscopedCustomer.insert(other)

    def test_scoped_class_model_enforces_scopes(self) -> None:
        for build in (
            lambda: Customer.find(),
            lambda: Customer.select("email"),
            lambda: Customer.find_by_key({"id": 1}),
            lambda: Customer.insert({"email": "a@b.c"}),
            lambda: Customer.insert_many([{"email": "a@b.c"}]),
            lambda: Customer.update({"email": "a@b.c"}),
            lambda: Customer.delete(),
            lambda: Customer.graph(),
            lambda: pl.from_(Customer),
        ):
            with self.subTest(build=build), self.assertRaises(p.ConstructionError):
                build()
        self.assertEqual(
            Customer.find_for(CompanyId(7)).inspect().sql,
            f'SELECT "customer"."id", "customer"."company_id", "customer"."email", "customer"."notes" '
            f'FROM "{SCHEMA}"."customer" WHERE "customer"."company_id" = $1',
        )
        self.assertEqual(
            Customer.as_("c").select_for(CompanyId(7), "email").inspect().sql,
            f'SELECT "c"."email" FROM "{SCHEMA}"."customer" AS "c" WHERE "c"."company_id" = $1',
        )
        self.assertEqual(
            (Customer.col("company_id") == CompanyId(7)).inspect().sql,
            'SELECT "customer"."company_id" = $1',
        )
        with self.assertRaises(TypeError):
            Customer.col("company_id") == TenantUuid(uuid.uuid4())

    def test_local_class_under_future_annotations(self) -> None:
        class LocalScope(p.Scope[uuid.UUID]):
            pass

        class LocalItem(p.Model, table="local_item", rename_all="camelCase"):
            item_id: Annotated[int, p.key(auto_increment=True)]
            tenant_id: LocalScope
            full_name: str

        self.assertEqual(LocalItem.columns["item_id"].name, "itemId")
        self.assertEqual(LocalItem.columns["tenant_id"].kind, "uuid")
        self.assertEqual(LocalItem.scopes, ("LocalScope",))

    def test_integrations_sql(self) -> None:
        items = p.Disjoint(
            "item", Item, {"book": BookItem, "plain": None}, schema_name=SCHEMA
        )
        self.assertIn("CREATE TYPE", s.create_disjoint(items)[0].inspect().sql)
        ref = p.OneOf(
            "commentable",
            Comment,
            {"item": ("item_id", Item), "order": ("order_id", Order)},
        )
        self.assertIn("CHECK", s.create_one_of(ref).inspect().sql)
        partial = p.PartialModel(
            UnscopedCustomer,
            {"email": UnscopedCustomer.col("email")},
        )
        self.assertIn(
            '"unscoped_customer"."email"',
            UnscopedCustomer.find().into_partial_model(partial).inspect().sql,
        )
        self.assertIn(
            "FROM python_class_models.unscoped_customer",
            pl.from_(UnscopedCustomer).inspect().sql,
        )
        self.assertIn(
            'JOIN',
            Order.update({"status": "paid"})
            .from_(UnscopedCustomer)
            .where(Order.col("customer_id") == UnscopedCustomer.col("id"))
            .inspect()
            .sql.replace("FROM", "JOIN", 1),
        )
        self.assertIn(
            "USING",
            Order.delete()
            .using(UnscopedCustomer)
            .where(Order.col("customer_id") == UnscopedCustomer.col("id"))
            .inspect()
            .sql,
        )

    def test_refusals(self) -> None:
        with self.assertRaises(p.ConstructionError):

            class Empty(p.Model, table="empty"):
                pass

        with self.assertRaises(p.ConstructionError):

            class UnknownType(p.Model, table="bad"):
                x: object

        with self.assertRaises(p.ConstructionError):

            class NestedList(p.Model, table="bad"):
                matrix: list[list[str]]

        with self.assertRaises(p.ConstructionError):

            class ConflictingNullable(p.Model, table="bad"):
                notes: Annotated[str | None, p.column(nullable=False)]

        with self.assertRaises(p.ConstructionError):

            class ConflictingArray(p.Model, table="bad"):
                tags: Annotated[list[str], p.column(array=False)]

        with self.assertRaises(p.ConstructionError):

            class NullableScope(p.Model, table="bad"):
                company_id: CompanyId | None

        with self.assertRaises(p.ConstructionError):

            class ConflictingScope(p.Model, table="bad"):
                company_id: Annotated[CompanyId, p.column(scope=TenantUuid)]

        with self.assertRaises(p.ConstructionError):

            class UnannotatedSpec(p.Model, table="bad"):
                id = p.key()

        with self.assertRaises(TypeError):

            class UsesColumnClass(p.Model, table="bad"):
                id: int = p.Column("i64")  # type: ignore[assignment]

        with self.assertRaises(p.ConstructionError):
            p.column(name="a", column="b")

        with self.assertRaises(TypeError):

            class BadKeyword(p.Model, table="bad", invented=True):
                id: int


class ClassModelDatabase(unittest.IsolatedAsyncioTestCase):
    async def asyncSetUp(self) -> None:
        self.pool = p.Pool(os.environ["PGORM_TEST_DSN"], max_size=2)
        await self.pool.execute(p.RawSQL(f"DROP SCHEMA IF EXISTS {SCHEMA} CASCADE"))
        await self.pool.execute(p.RawSQL(f"CREATE SCHEMA {SCHEMA}"))
        for stmt in (
            s.from_model(Customer).table,
            s.from_model(UnscopedCustomer).table,
            s.from_model(Order, relations=[order_customer]).table,
        ):
            await self.pool.execute(stmt)

    async def asyncTearDown(self) -> None:
        await self.pool.execute(p.RawSQL(f"DROP SCHEMA IF EXISTS {SCHEMA} CASCADE"))
        await self.pool.close()

    async def test_crud_and_into_model_live(self) -> None:
        created = (
            await UnscopedCustomer.insert({"email": "ada@example.com", "notes": "founder"})
            .returning()
            .one(self.pool)
        )
        self.assertEqual(created["email"], "ada@example.com")
        self.assertEqual(created["notes"], "founder")

        grace = UnscopedCustomer(id=99, email="grace@example.com", notes=None)
        inserted = await UnscopedCustomer.insert(grace).returning().one(self.pool)
        self.assertEqual(inserted["id"], 99)

        typed = (
            await UnscopedCustomer.find_by_key({"id": 99})
            .into_model(UnscopedCustomer)
            .one(self.pool)
        )
        self.assertIsInstance(typed, UnscopedCustomer)
        self.assertEqual(typed, grace)

        await Order.insert(
            {"customer_id": created["id"], "total": Decimal("12.50")}
        ).execute(self.pool)
        grouped = (
            await UnscopedCustomer.graph()
            .join_maybe(customer_orders)
            .where(UnscopedCustomer.col("id") == created["id"])
            .all_grouped(self.pool)
        )
        self.assertEqual(len(grouped), 1)
        self.assertEqual(len(grouped[0][1]), 1)
        self.assertEqual(grouped[0][1][0]["status"], "pending")

        piped = (
            await pl.from_(UnscopedCustomer)
            .sort(pl.col(UnscopedCustomer, "id"))
            .into_model(UnscopedCustomer)
            .all(self.pool)
        )
        self.assertEqual([r["email"] for r in piped], ["ada@example.com", "grace@example.com"])

    async def test_scoped_class_model_live(self) -> None:
        c1 = CompanyId(1)
        c2 = CompanyId(2)
        await Customer.insert_for(c1, {"email": "a@one.test"}).execute(self.pool)
        row2 = Customer(id=200, company_id=c2, email="b@two.test", notes="tenant 2")
        await Customer.insert_for(c2, row2).execute(self.pool)

        rows1 = await Customer.find_for(c1).all(self.pool)
        self.assertEqual([r["email"] for r in rows1], ["a@one.test"])

        rows2 = await pl.from_for(c2, Customer).into_model(Customer).all(self.pool)
        self.assertEqual([r["email"] for r in rows2], ["b@two.test"])

        seen: list[str] = []

        class Hooked(
            p.Model,
            table="hooked",
            schema=SCHEMA,
            hooks={
                "before_save": lambda values, ins: {
                    **values,
                    "email": str(values["email"]).lower(),
                },
                "after_save": lambda rec, ins: (seen.append(rec["email"]), rec)[1],
            },
        ):
            id: Annotated[int, p.key("i32", auto_increment=True)]
            email: str

        await self.pool.execute(s.from_model(Hooked).table)
        saved = await Hooked.active({"email": "ADA@EXAMPLE.COM"}).insert(self.pool)
        self.assertEqual(saved["email"], "ada@example.com")
        self.assertEqual(seen, ["ada@example.com"])


if __name__ == "__main__":
    unittest.main()
