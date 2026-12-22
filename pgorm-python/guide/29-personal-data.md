# Personal data

Some of what a program stores is about a person: a customer's name, the
message they wrote, the invoice they were sent. Some is data an organisation
guards whoever it is about, such as the token a card is charged by. pgorm
supplies an *inventory* of that data, declared once in the program, and the
mechanics to act on it: it finds every row about one person, exports it,
erases it as each kind of data says, and compiles the same declarations into
the database, so an engineer in `psql` exporting or erasing someone calls the
functions the program calls.

What pgorm does not supply is a judgement. Whether a field is personal, whose
it is, why it is kept and for how long are the program's declarations, and
pgorm checks that they are complete and consistent, not that they are right.
Whether an application meets a law or a standard is the application's, and
nothing in this chapter makes an application compliant with one. The Rust
guide's [What stays outside
pgorm](../../docs/guide/25-personal-data.md#what-stays-outside-pgorm) holds
for Python as well.

## Declaring subjects, activities, holds and categories

A program keeps its privacy declarations in one module that every model
imports from:

- A **subject** is a subclass of `pgorm.Subject[T]` naming whose data it is,
  optionally setting `name`, `label` and `layer`. An instance (`CustomerId(7)`)
  is frozen and equal to another of the same class and value.
- A **classification scheme** is a subclass of `pgorm.Classification` (an
  `enum.Enum`) whose members are levels in rank order, lowest first.
- A **recipient** (`pgorm.Recipient`) names where data goes, its
  `pgorm.RecipientKind` and the ISO 3166-1 alpha-2 `countries` it holds it in.
- An **activity** (`pgorm.Activity`) names why data is processed: its
  `purposes`, `recipients`, `gate` (`pgorm.Gate.None_`, `OptOut`, `OptIn`),
  `automated_decisions` and `when_restricted`.
- A **hold** (`pgorm.Hold`) names why a timed category is kept past erasure
  until its period ends.
- A **category** is `pgorm.PersonalData` (for personal data) or
  `pgorm.ClassifiedData` (for classified data relating to no subject), naming
  `retain` (`pgorm.Retain.UntilErasure`, `UntilDeleted`, or
  `pgorm.retain_for(years=.., from_=..)`) and `erase` (`pgorm.Erase.Null`,
  `Pseudonymise`, `DeleteRow`, or `pgorm.replace(value)`).

Each declaration is validated immediately as it is built and raises
`pgorm.ConstructionError` in pgorm's words if inconsistent.

```python
import pgorm as p


class CustomerId(p.Subject[int], name="customer", label="Customers"):
    pass


class Sensitivity(p.Classification):
    INTERNAL = "Internal"
    CONFIDENTIAL = "Confidential"
    RESTRICTED = "Restricted"


Hosting = p.Recipient(
    "hosting",
    kind=p.RecipientKind.Processor,
    countries=["NO"],
)
Mailer = p.Recipient(
    "mailer",
    label="Newsletter service",
    kind=p.RecipientKind.Processor,
    countries=["IE"],
)

Orders = p.Activity(
    "orders",
    purposes=["taking, baking and delivering orders"],
    recipients=[Hosting],
    gate=p.Gate.None_,
)
Newsletter = p.Activity(
    "newsletter",
    purposes=["sending the monthly newsletter"],
    recipients=[Hosting, Mailer],
    gate=p.Gate.OptIn,
)

Bookkeeping = p.Hold("bookkeeping", label="Bookkeeping law")
ConsentRecords = p.Hold("consent_records", label="Consent records")

Contact = p.PersonalData(
    "contact",
    label="Contact details",
    activity=Orders,
    retain=p.Retain.UntilErasure,
    erase=p.Erase.Null,
    level=Sensitivity.CONFIDENTIAL,
)
Email = p.PersonalData(
    "email",
    label="Email address",
    activity=[Orders, Newsletter],
    retain=p.Retain.UntilErasure,
    erase=p.Erase.Pseudonymise,
    level=Sensitivity.CONFIDENTIAL,
)
Invoice = p.PersonalData(
    "invoice",
    label="Invoice",
    activity=Orders,
    retain=p.retain_for(years=5, from_="issued_at"),
    erase=p.Erase.Null,
    hold=Bookkeeping,
    level=Sensitivity.CONFIDENTIAL,
)
PaymentToken = p.ClassifiedData(
    "payment_token",
    label="Payment token",
    retain=p.Retain.UntilDeleted,
    erase=p.Erase.Null,
    level=Sensitivity.RESTRICTED,
)

assert CustomerId(7) == CustomerId(7)
assert Newsletter.gate == p.Gate.OptIn
assert Contact.is_personal
assert not PaymentToken.is_personal
```

## Marking model columns and masking records

On an object-form `Model`, a subject column sets `subject=CustomerId`, a
personal column sets `personal=Contact`, a classified column sets
`classified=PaymentToken`, and a retention clock sets `retain_from=True`.
When a table has more than one subject column or reaches its subject through a
`belongs_to` relation, `of` names the link: a column name (`of="sender_id"`),
`pgorm.any_of(..)`, `pgorm.all_of(..)` or `pgorm.via(Thread)`. A table that
links a subject and holds nothing personal beyond the link sets
`no_personal_data=True`.

On a class-form `pgorm.Model` subclass, a subject column is found directly from
its annotation (`customer_id: CustomerId`, or `Annotated[CustomerId,
pgorm.key()]`), a personal or classified field names its category in
`Annotated` (`name: Annotated[str | None, Contact]`, `card_token: Annotated[str
| None, Token]`), subject links and retention clocks sit beside it as
`pgorm.of("sender_id")`, `pgorm.of(pgorm.via(Thread))`,
`pgorm.of(pgorm.any_of(..))`, `pgorm.of(pgorm.all_of(..))` and
`pgorm.retain_from`, and the class keywords `no_personal_data=True` and
`gated=True` opt a table out or gate it. Both forms lower to the same table
shape, the same migration SQL and the same refusals.

A record's `repr` — and a class-model instance's `repr` — prints personal
fields as `<personal>` and classified fields as `<classified>`, while leaving
field access and JSON serialization plain.

```python
import asyncio
import json
import os
import pgorm as p
from pgorm import schema as s


class CustomerId(p.Subject[int], name="customer", label="Customers"):
    pass


Orders = p.Activity(
    "orders",
    purposes=["taking and delivering orders"],
    gate=p.Gate.None_,
)
Contact = p.PersonalData(
    "contact",
    activity=Orders,
    retain=p.Retain.UntilErasure,
    erase=p.Erase.Null,
)
GiftNote = p.PersonalData(
    "gift_note",
    activity=Orders,
    retain=p.Retain.UntilErasure,
    erase=p.replace("[erased]"),
)
Token = p.ClassifiedData(
    "token",
    retain=p.Retain.UntilDeleted,
    erase=p.Erase.Null,
)

Customer = p.Model(
    "privacy_customer",
    {
        "id": p.Column("i64", primary_key=True, subject=CustomerId),
        "name": p.Column("text", nullable=True, personal=Contact),
        "card_token": p.Column("text", nullable=True, classified=Token),
    },
)
Gift = p.Model(
    "privacy_gift",
    {
        "id": p.Column("i64", primary_key=True),
        "giver_id": p.Column("i64", nullable=True, subject=CustomerId, personal=Contact),
        "receiver_id": p.Column("i64", nullable=True, subject=CustomerId, personal=Contact),
        "card": p.Column(
            "text",
            nullable=True,
            personal=GiftNote,
            of=p.all_of("giver_id", "receiver_id"),
        ),
    },
)


async def main() -> None:
    async with p.Pool(os.environ["DATABASE_URL"], max_size=2) as pool:
        await pool.execute(s.from_model(Customer).table)
        await pool.execute(s.from_model(Gift).table)
        await Customer.insert(
            {"id": 1, "name": "Ada", "card_token": "tok_live_secret"}
        ).execute(pool)
        row = await Customer.find_by_key({"id": 1}).one(pool)
        assert "name=<personal>" in repr(row)
        assert "card_token=<classified>" in repr(row)
        assert "Ada" not in repr(row)
        assert "tok_live_secret" not in repr(row)
        assert row["name"] == "Ada"
        assert json.loads(json.dumps(dict(row)))["card_token"] == "tok_live_secret"


asyncio.run(main())
```

The same schema written as annotated `pgorm.Model` subclasses — including a
`retain_from` clock, a `via` link through a `belongs_to` relation and a
`no_personal_data=True` audit table — lowers identically and passes straight
into `personal.Inventory`:

```python
from __future__ import annotations

import asyncio
from datetime import datetime
import os
from typing import Annotated
import pgorm as p
from pgorm import personal, schema as s


class CustomerId(p.Subject[int], name="customer", label="Customers"):
    pass


Orders = p.Activity(
    "orders",
    purposes=["taking and delivering orders"],
    gate=p.Gate.None_,
)
EvidenceHold = p.Hold("evidence", label="Choice records")
Contact = p.PersonalData(
    "contact",
    activity=Orders,
    retain=p.Retain.UntilErasure,
    erase=p.Erase.Null,
)
GiftNote = p.PersonalData(
    "gift_note",
    activity=Orders,
    retain=p.retain_for(years=2, from_="created_at"),
    erase=p.replace("[erased]"),
)
Token = p.ClassifiedData(
    "token",
    retain=p.Retain.UntilDeleted,
    erase=p.Erase.Null,
)


class Customer(p.Model, table="cls_privacy_customer"):
    id: Annotated[CustomerId, p.key()]
    name: Annotated[str | None, Contact]
    card_token: Annotated[str | None, Token]


class Gift(p.Model, table="cls_privacy_gift"):
    id: Annotated[int, p.key()]
    giver_id: Annotated[CustomerId | None, Contact]
    receiver_id: Annotated[CustomerId | None, Contact]
    card: Annotated[str | None, GiftNote, p.of(p.all_of("giver_id", "receiver_id"))]
    sent_at: Annotated[datetime, p.retain_from]


class Order(p.Model, table="cls_privacy_order"):
    id: Annotated[int, p.key()]
    customer_id: CustomerId
    delivery_address: Annotated[str | None, Contact]


class OrderNote(p.Model, table="cls_privacy_order_note"):
    id: Annotated[int, p.key()]
    order_id: int
    body: Annotated[str | None, Contact, p.of(p.via(Order))]


class CustomerEvent(p.Model, table="cls_privacy_event", no_personal_data=True):
    id: Annotated[int, p.key()]
    customer_id: CustomerId
    event_kind: str


OrderNote.belongs_to(Order, from_="order_id", to="id")


async def main() -> None:
    inv = personal.Inventory(
        [Customer, Gift, Order, OrderNote, CustomerEvent],
        functions=personal.Functions.Invoker,
        evidence=personal.evidence(years=3, hold=EvidenceHold),
    )
    assert inv.completeness() == []

    instance = Customer(id=CustomerId(1), name="Ada", card_token="tok_live_secret")
    assert "name=<personal>" in repr(instance)
    assert "card_token=<classified>" in repr(instance)
    assert "Ada" not in repr(instance)

    async with p.Pool(os.environ["DATABASE_URL"], max_size=2) as pool:
        await pool.execute(s.from_model(Customer).table)
        await Customer.insert(instance).execute(pool)
        row = await Customer.find_by_key({"id": 1}).one(pool)
        assert "name=<personal>" in repr(row)
        assert row["name"] == "Ada"


asyncio.run(main())
```

## Inventory, freezing, export, erasure and gates

`pgorm.personal.Inventory` takes the models (and any registered Rust entities),
the regimes it applies, optional scope `context`, and the two required
keyword-only choices `functions` (`Functions.Definer` or `Functions.Invoker`)
and `evidence` (`pgorm.personal.evidence(years=.., hold=..)`).

Freeze the generated database layer with `inventory.migration_file(name)` into
your migrations directory and guard against drift in tests with
`inventory.check_frozen(directory)`. Once migrated, `verify(conn)`,
`export(conn, subject)`, `key(PseudonymKey(data)).erase(conn, subject)`,
`sweep(conn, batch)`, `opt_in` / `opt_out`, `restrict` / `unrestrict`,
`disclose` and `recipients` all run against the layer's functions. On a gated
model, statements run under an `Activity` (or a `ScopeContext` holding one),
which enforces the gate and purpose limitation when built.

```python
import asyncio
import os
import tempfile
from pathlib import Path
import pgorm as p
from pgorm import personal, schema as s


class CustomerId(
    p.Subject[int], name="customer", label="Customers", layer="guide_personal_layer"
):
    pass


Orders = p.Activity("orders", purposes=["order fulfilment"], gate=p.Gate.None_)
Newsletter = p.Activity("newsletter", purposes=["monthly newsletter"], gate=p.Gate.OptIn)
EvidenceHold = p.Hold("evidence", label="Choice records")

Email = p.PersonalData(
    "email",
    activity=[Orders, Newsletter],
    retain=p.Retain.UntilErasure,
    erase=p.Erase.Pseudonymise,
)
Name = p.PersonalData(
    "name",
    activity=Orders,
    retain=p.Retain.UntilErasure,
    erase=p.Erase.Null,
)

Customer = p.Model(
    "guide_customer",
    {
        "id": p.Column("i64", primary_key=True, subject=CustomerId),
        "name": p.Column("text", nullable=True, personal=Name),
        "email": p.Column("text", nullable=True, personal=Email),
    },
)


async def main() -> None:
    inv = personal.Inventory(
        [Customer],
        functions=personal.Functions.Invoker,
        evidence=personal.evidence(years=3, hold=EvidenceHold),
    )
    assert inv.completeness() == []

    async with p.Pool(os.environ["DATABASE_URL"], max_size=2) as pool:
        await pool.execute(p.RawSQL("CREATE EXTENSION IF NOT EXISTS pgcrypto"))
        await pool.execute(s.from_model(Customer).table)

        with tempfile.TemporaryDirectory() as directory:
            mig = inv.migration_file("m20260101_000001_personal_layer")
            assert mig.freeze(Path(directory))
            inv.check_frozen(directory)
            await pool.batch_execute(mig.text)

        assert await inv.verify(pool) == []

        await Customer.insert_for(
            Orders, {"id": 1, "name": "Ada", "email": "ada@example.com"}
        ).execute(pool)

        # Newsletter is OptIn: hidden until the subject opts in.
        assert await Customer.select_for(Newsletter, "id", "email").all(pool) == []
        await inv.choice("v1", "ada").opt_in(pool, CustomerId(1), Newsletter)
        rows = await Customer.select_for(Newsletter, "id", "email").all(pool)
        assert [r["id"] for r in rows] == [1]

        exported = await inv.export(pool, CustomerId(1))
        assert exported.subject.name == "customer"
        assert "ada@example.com" not in repr(exported)

        key = personal.PseudonymKey(bytes(range(32)))
        assert repr(key) == "PseudonymKey(<redacted>)"
        report = await inv.key(key).erase(pool, CustomerId(1))
        assert any(f.column == "email" for f in report.tables[0].pseudonymised)
        assert any(f.column == "name" for f in report.tables[0].erased)


asyncio.run(main())
```

## Regimes and reports

Pass a law's facts by its keyword (`gdpr=`, `uk_gdpr=`, `ccpa=`, `app=`) and
apply the regimes on `Inventory(..., regimes=[pgorm.gdpr.GDPR, pgorm.ccpa.CCPA,
pgorm.app.APP])`. Missing or inconsistent facts are refused when declared or
when the inventory is built. Each regime module produces typed frozen report
dataclasses (`pgorm.gdpr.records(inv)`, `pgorm.gdpr.processor_records(inv,
customers)`, `pgorm.gdpr.portable(export)`, `pgorm.ccpa.disclosures(inv)` and
`pgorm.app.policy_facts(inv)`), each rendering Markdown through `str(report)`.
For a law pgorm does not ship, subclass `pgorm.personal.Regime` and pass its
facts through `facts={"lgpd": {...}}`.

```python
from typing import Any
import pgorm as p
from pgorm import app, ccpa, gdpr, personal


class CustomerId(p.Subject[int], name="customer", label="Customers"):
    pass


class LgpdRegime(personal.Regime):
    name = "lgpd"

    def read_facts(
        self, declaration: personal.DeclarationInfo, facts: dict[str, Any]
    ) -> dict[str, Any]:
        if declaration.kind == "activity" and "hipotese" not in facts:
            raise p.ConstructionError("activity must name its LGPD hipotese")
        return facts


Hosting = p.Recipient(
    "hosting",
    kind=p.RecipientKind.Processor,
    countries=["DE"],
    gdpr=gdpr.Recipient(),
    ccpa=ccpa.Recipient(kind=ccpa.RecipientKind.ServiceProvider),
    app=app.Recipient(overseas=[("DE", app.OverseasGround.ReasonableSteps)]),
    facts={"lgpd": {"operador": True}},
)
Orders = p.Activity(
    "orders",
    purposes=["taking and delivering orders"],
    recipients=[Hosting],
    gate=p.Gate.None_,
    gdpr=gdpr.Activity(basis=gdpr.Basis.Contract, direct_marketing=False),
    ccpa=ccpa.Activity(
        business_purposes=[ccpa.BusinessPurpose.PerformingServices],
        sold=False,
        shared=False,
    ),
    app=app.Activity(purpose=app.Purpose.Primary, direct_marketing=False),
    facts={"lgpd": {"hipotese": "execucao_contrato"}},
)
ConsentRecords = p.Hold(
    "consent_records",
    gdpr=gdpr.Hold(ground=gdpr.HoldGround.LegalClaims),
    ccpa=ccpa.Hold(exception=ccpa.Exception.LegalObligation),
    app=app.Hold(reason=app.HoldReason.RequiredByLaw),
    facts={"lgpd": {"artigo": "16"}},
)
Contact = p.PersonalData(
    "contact",
    activity=Orders,
    retain=p.Retain.UntilErasure,
    erase=p.Erase.Null,
    gdpr=gdpr.Category(),
    ccpa=ccpa.Category(
        category=ccpa.CategoryKind.Identifiers,
        retention_criteria="while account is active",
    ),
    app=app.Category(),
    facts={"lgpd": {"sensivel": False}},
)
Customer = p.Model(
    "customer",
    {
        "id": p.Column("i64", primary_key=True, subject=CustomerId),
        "name": p.Column("text", nullable=True, personal=Contact),
    },
)

inv = personal.Inventory(
    [Customer],
    regimes=[gdpr.GDPR, ccpa.CCPA, app.APP, LgpdRegime()],
    functions=personal.Functions.Invoker,
    evidence=personal.evidence(years=6, hold=ConsentRecords),
)
assert inv.regimes == ("gdpr", "ccpa", "app", "lgpd")
assert "orders" in str(gdpr.records(inv))
assert len(ccpa.disclosures(inv).categories) == 1
assert app.policy_facts(inv).overseas.likely
assert "lgpd" in inv.report().activities[0].facts
```
