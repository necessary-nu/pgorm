"""Personal and classified data declarations, regimes, inventory, gates, and
masking (`python.personal-data`)."""

from __future__ import annotations

import json
import os
import tempfile
import unittest
import uuid
from dataclasses import dataclass
from datetime import UTC, datetime
from pathlib import Path
from typing import Any
from urllib.parse import parse_qs, urlsplit, urlunsplit

import pgorm as p
from pgorm import app, ccpa, gdpr, personal
from pgorm import pipeline as pl
from pgorm import schema as s

# ---------------------------------------------------------------------------
# Shared domain declarations
# ---------------------------------------------------------------------------


class CustomerId(p.Subject[int], name="customer", label="Customers"):
    pass


class EducatorId(p.Subject[uuid.UUID], name="educator", label="Educators"):
    pass


class BakeryId(p.Scope[int]):
    pass


class Sensitivity(p.Classification):
    INTERNAL = "Internal"
    CONFIDENTIAL = "Confidential"
    RESTRICTED = "Restricted"


Hosting = p.Recipient(
    "hosting",
    label="EU Hosting",
    kind=p.RecipientKind.Processor,
    countries=["DE"],
    gdpr=gdpr.Recipient(),
    uk_gdpr=gdpr.Recipient(transfers=[("DE", gdpr.Transfer.Adequacy)]),
    ccpa=ccpa.Recipient(kind=ccpa.RecipientKind.ServiceProvider),
    app=app.Recipient(overseas=[("DE", app.OverseasGround.ReasonableSteps)]),
)

Mailer = p.Recipient(
    "mailer",
    label="Newsletter Mailer",
    kind=p.RecipientKind.Processor,
    countries=["US"],
    gdpr=gdpr.Recipient(transfers=[("US", gdpr.Transfer.StandardClauses)]),
    uk_gdpr=gdpr.Recipient(transfers=[("US", gdpr.Transfer.Addendum)]),
    ccpa=ccpa.Recipient(kind=ccpa.RecipientKind.ServiceProvider),
    app=app.Recipient(overseas=[("US", app.OverseasGround.ReasonableSteps)]),
)

Orders = p.Activity(
    "orders",
    label="Order fulfilment",
    purposes=["taking, baking and delivering orders"],
    recipients=[Hosting],
    gate=p.Gate.None_,
    automated_decisions=[],
    when_restricted=p.WhenRestricted.Stop,
    gdpr=gdpr.Activity(basis=gdpr.Basis.Contract, direct_marketing=False),
    uk_gdpr=gdpr.Activity(basis=gdpr.Basis.Contract, direct_marketing=False),
    ccpa=ccpa.Activity(
        business_purposes=[ccpa.BusinessPurpose.PerformingServices],
        sold=False,
        shared=False,
    ),
    app=app.Activity(purpose=app.Purpose.Primary, direct_marketing=False),
)

Newsletter = p.Activity(
    "newsletter",
    label="Monthly newsletter",
    purposes=["sending the monthly newsletter"],
    recipients=[Hosting, Mailer],
    gate=p.Gate.OptIn,
    automated_decisions=[],
    when_restricted=p.WhenRestricted.Stop,
    gdpr=gdpr.Activity(basis=gdpr.Basis.Consent, direct_marketing=True),
    uk_gdpr=gdpr.Activity(basis=gdpr.Basis.Consent, direct_marketing=True),
    ccpa=ccpa.Activity(
        business_purposes=[ccpa.BusinessPurpose.AdvertisingAndMarketing],
        sold=False,
        shared=False,
    ),
    app=app.Activity(purpose=app.Purpose.Consent, direct_marketing=True),
)

Billing = p.Activity(
    "billing",
    label="Billing & accounting",
    purposes=["issuing invoices and keeping tax records"],
    recipients=[Hosting],
    gate=p.Gate.None_,
    automated_decisions=[],
    when_restricted=p.WhenRestricted.Continue,
    gdpr=gdpr.Activity(
        basis=gdpr.Basis.LegalObligation,
        direct_marketing=False,
        restricted=gdpr.RestrictedGround.LegalClaims,
    ),
    uk_gdpr=gdpr.Activity(
        basis=gdpr.Basis.LegalObligation,
        direct_marketing=False,
        restricted=gdpr.RestrictedGround.LegalClaims,
    ),
    ccpa=ccpa.Activity(
        business_purposes=[ccpa.BusinessPurpose.Auditing],
        sold=False,
        shared=False,
    ),
    app=app.Activity(purpose=app.Purpose.AuthorisedByLaw, direct_marketing=False),
)

HostedProcessing = p.Activity(
    "hosted_processing",
    label="Hosted bakery workspace",
    purposes=["storing messages on behalf of partner bakeries"],
    recipients=[Hosting],
    gate=p.Gate.None_,
    processor=True,
    gdpr=gdpr.Activity(basis=gdpr.Basis.Contract, direct_marketing=False),
    uk_gdpr=gdpr.Activity(basis=gdpr.Basis.Contract, direct_marketing=False),
    ccpa=ccpa.Activity(
        business_purposes=[ccpa.BusinessPurpose.PerformingServices],
        sold=False,
        shared=False,
    ),
    app=app.Activity(purpose=app.Purpose.Primary, direct_marketing=False),
)

Bookkeeping = p.Hold(
    "bookkeeping",
    label="Bookkeeping law",
    gdpr=gdpr.Hold(ground=gdpr.HoldGround.LegalObligation),
    uk_gdpr=gdpr.Hold(ground=gdpr.HoldGround.LegalObligation),
    ccpa=ccpa.Hold(exception=ccpa.Exception.LegalObligation),
    app=app.Hold(reason=app.HoldReason.RequiredByLaw),
)

ConsentRecords = p.Hold(
    "consent_records",
    label="Accountability records",
    gdpr=gdpr.Hold(ground=gdpr.HoldGround.LegalClaims),
    uk_gdpr=gdpr.Hold(ground=gdpr.HoldGround.LegalClaims),
    ccpa=ccpa.Hold(exception=ccpa.Exception.LegalObligation),
    app=app.Hold(reason=app.HoldReason.RequiredByLaw),
)

Contact = p.PersonalData(
    "contact",
    label="Contact details",
    activity=Orders,
    retain=p.Retain.UntilErasure,
    erase=p.Erase.Null,
    level=Sensitivity.CONFIDENTIAL,
    gdpr=gdpr.Category(),
    uk_gdpr=gdpr.Category(),
    ccpa=ccpa.Category(
        category=ccpa.CategoryKind.Identifiers,
        retention_criteria="kept while customer account is open",
    ),
    app=app.Category(),
)

Email = p.PersonalData(
    "email",
    label="Email address",
    activity=[Orders, Newsletter],
    retain=p.Retain.UntilErasure,
    erase=p.Erase.Pseudonymise,
    level=Sensitivity.CONFIDENTIAL,
    anon="anon.fake_email()",
    gdpr=gdpr.Category(),
    uk_gdpr=gdpr.Category(),
    ccpa=ccpa.Category(
        category=ccpa.CategoryKind.Identifiers,
        retention_criteria="kept until customer erasure",
    ),
    app=app.Category(),
)

DerivedScore = p.PersonalData(
    "loyalty_score",
    label="Loyalty score",
    activity=Newsletter,
    retain=p.Retain.UntilErasure,
    erase=p.Erase.Null,
    source=p.Source.Derived,
    level=Sensitivity.INTERNAL,
    gdpr=gdpr.Category(),
    uk_gdpr=gdpr.Category(),
    ccpa=ccpa.Category(
        category=ccpa.CategoryKind.Inferences,
        retention_criteria="kept until opt-out or erasure",
    ),
    app=app.Category(),
)

InvoiceTotal = p.PersonalData(
    "invoice_total",
    label="Invoice total",
    activity=Billing,
    retain=p.retain_for(years=5, from_="issued_at"),
    erase=p.Erase.Null,
    hold=Bookkeeping,
    level=Sensitivity.CONFIDENTIAL,
    gdpr=gdpr.Category(),
    uk_gdpr=gdpr.Category(),
    ccpa=ccpa.Category(category=ccpa.CategoryKind.Commercial),
    app=app.Category(),
)

GiftNote = p.PersonalData(
    "gift_note",
    label="Gift card message",
    activity=Orders,
    retain=p.Retain.UntilErasure,
    erase=p.replace("[erased]"),
    level=Sensitivity.INTERNAL,
    gdpr=gdpr.Category(),
    uk_gdpr=gdpr.Category(),
    ccpa=ccpa.Category(
        category=ccpa.CategoryKind.CustomerRecords,
        retention_criteria="kept until both giver and receiver are erased",
    ),
    app=app.Category(),
)

WorkspaceMsg = p.PersonalData(
    "workspace_msg",
    label="Workspace message",
    activity=HostedProcessing,
    retain=p.Retain.UntilErasure,
    erase=p.Erase.DeleteRow,
    level=Sensitivity.CONFIDENTIAL,
    gdpr=gdpr.Category(),
    uk_gdpr=gdpr.Category(),
    ccpa=ccpa.Category(
        category=ccpa.CategoryKind.CustomerRecords,
        retention_criteria="kept while workspace exists",
    ),
    app=app.Category(),
)

PaymentToken = p.ClassifiedData(
    "payment_token",
    label="Payment token",
    retain=p.Retain.UntilDeleted,
    erase=p.Erase.Null,
    level=Sensitivity.RESTRICTED,
)


@dataclass(frozen=True)
class BakeryCampaign(p.ScopeContext):
    bakery: BakeryId
    activity: p.Activity


class DeclarationsAndRegimes(unittest.TestCase):
    # [spec:pgorm:req:python.personal-data/test]
    # [spec:pgorm:req:bindings.personal-data/test]
    def test_subjects_classifications_and_declarations(self) -> None:
        uid = uuid.uuid4()
        self.assertEqual(CustomerId(7), CustomerId(7))
        self.assertNotEqual(CustomerId(7), CustomerId(8))
        self.assertEqual(hash(CustomerId(7)), hash(CustomerId(7)))
        self.assertEqual(EducatorId(uid), EducatorId(uid))
        self.assertEqual(CustomerId._subject_def.name, "customer")
        self.assertEqual(CustomerId._subject_def.label, "Customers")
        self.assertEqual(EducatorId._subject_def.key_type, "uuid")
        with self.assertRaises(AttributeError):
            CustomerId(1).value = 2
        with self.assertRaises(TypeError):
            p.Subject(1)

        # Invalid declarations fail immediately with ConstructionError in Rust's words.
        with self.assertRaises(p.ConstructionError):

            class BadName(p.Subject[int], name="Bad-Name"):
                pass

        with self.assertRaises(p.ConstructionError):

            class EmptyScheme(p.Classification):
                pass

        with self.assertRaises(p.ConstructionError):
            p.Recipient("bad", kind=p.RecipientKind.Processor, countries=["XX"])

        with self.assertRaises(p.ConstructionError):
            p.Activity("empty", purposes=[], gate=p.Gate.None_)

        with self.assertRaises(p.ConstructionError):
            p.PersonalData(
                "bad_hold",
                activity=Orders,
                retain=p.Retain.UntilErasure,
                erase=p.Erase.Null,
                hold=Bookkeeping,
            )

        with self.assertRaises(p.ConstructionError):
            p.PersonalData(
                "bad_retain",
                activity=Orders,
                retain=p.Retain.UntilDeleted,
                erase=p.Erase.Null,
            )

        with self.assertRaises(p.ConstructionError):
            p.ClassifiedData(
                "bad_classified",
                retain=p.Retain.UntilErasure,
                erase=p.Erase.Null,
            )

        # Regime checks refuse inconsistent declarations at declaration time.
        with self.assertRaises(p.ConstructionError):
            p.Activity(
                "bad_gdpr",
                purposes=["marketing"],
                gate=p.Gate.None_,
                gdpr=gdpr.Activity(basis=gdpr.Basis.Consent, direct_marketing=False),
            )

        with self.assertRaises(p.ConstructionError):
            p.Activity(
                "bad_ccpa",
                purposes=["selling"],
                gate=p.Gate.None_,
                ccpa=ccpa.Activity(
                    business_purposes=[ccpa.BusinessPurpose.AdvertisingAndMarketing],
                    sold=True,
                    shared=False,
                ),
            )

    # [spec:pgorm:req:python.personal-data/test]
    # [spec:pgorm:req:bindings.personal-data/test]
    def test_model_column_and_table_checks(self) -> None:
        # Subject column kind mismatch refused at declaration time.
        with self.assertRaises(p.ConstructionError) as ctx:
            p.Model(
                "bad_subj",
                {"id": p.Column("text", primary_key=True, subject=CustomerId)},
            )
        self.assertIn("customer", str(ctx.exception))

        # Erase.Null on non-nullable column refused.
        with self.assertRaises(p.ConstructionError):
            p.Model(
                "bad_null",
                {
                    "id": p.Column("i64", primary_key=True, subject=CustomerId),
                    "name": p.Column("text", nullable=False, personal=Contact),
                },
            )

        # Erase.Pseudonymise on non-text column refused.
        with self.assertRaises(p.ConstructionError):
            p.Model(
                "bad_pseudo",
                {
                    "id": p.Column("i64", primary_key=True, subject=CustomerId),
                    "code": p.Column("i64", nullable=True, personal=Email),
                },
            )

        # no_personal_data beside personal column refused.
        with self.assertRaises(p.ConstructionError):
            p.Model(
                "bad_npd",
                {
                    "id": p.Column("i64", primary_key=True, subject=CustomerId),
                    "name": p.Column("text", nullable=True, personal=Contact),
                },
                no_personal_data=True,
            )

        # Missing retention clock refused.
        with self.assertRaises(p.ConstructionError):
            p.Model(
                "bad_clock",
                {
                    "id": p.Column("i64", primary_key=True),
                    "customer_id": p.Column("i64", subject=CustomerId),
                    "total": p.Column("i64", nullable=True, personal=InvoiceTotal),
                },
            )

        # Two subject columns without `of` refused.
        with self.assertRaises(p.ConstructionError):
            p.Model(
                "bad_two_subj",
                {
                    "id": p.Column("i64", primary_key=True),
                    "a_id": p.Column(
                        "i64", nullable=True, subject=CustomerId, personal=Contact
                    ),
                    "b_id": p.Column(
                        "i64", nullable=True, subject=CustomerId, personal=Contact
                    ),
                    "note": p.Column("text", nullable=True, personal=GiftNote),
                },
            )

    # [spec:pgorm:req:python.personal-data/test]
    # [spec:pgorm:req:bindings.personal-regimes/test]
    def test_first_party_and_custom_python_regimes(self) -> None:
        customer = p.Model(
            "customer",
            {
                "id": p.Column("i64", primary_key=True, subject=CustomerId),
                "name": p.Column("text", nullable=True, personal=Contact),
                "email": p.Column("text", nullable=True, personal=Email),
            },
        )
        msg = p.Model(
            "workspace_msg",
            {
                "id": p.Column("i64", primary_key=True),
                "customer_id": p.Column("i64", subject=CustomerId),
                "body": p.Column("text", personal=WorkspaceMsg),
            },
        )

        inv = personal.Inventory(
            [customer, msg],
            regimes=[gdpr.GDPR, gdpr.UK_GDPR, ccpa.CCPA, app.APP],
            functions=personal.Functions.Invoker,
            evidence=personal.evidence(years=6, hold=ConsentRecords),
        )
        self.assertEqual(inv.completeness(), [])
        self.assertEqual(inv.regimes, ("gdpr", "uk_gdpr", "ccpa", "app"))

        rep = inv.report()
        self.assertEqual(rep.function_security, "invoker")
        self.assertIn("customer", [s.name for s in rep.subjects])
        self.assertIn("Contact details", str(rep))

        # GDPR Art. 30(1) controller records & Art. 30(2) processor records
        g_rec = gdpr.records(inv)
        self.assertIsNotNone(g_rec.regime("gdpr"))
        self.assertIsNotNone(g_rec.regime("uk_gdpr"))
        self.assertIn("Order fulfilment", str(g_rec))

        cust_list = [
            personal.Customer("Acme Bakery", "dpo@acme.example", "bakery_id = 1")
        ]
        p_rec = gdpr.processor_records(inv, cust_list)
        self.assertEqual(len(p_rec.regimes), 2)
        self.assertIn("Acme Bakery", str(p_rec))
        self.assertIn("Acme Bakery", str(inv.processor_report(cust_list)))

        c_disc = ccpa.disclosures(inv)
        self.assertTrue(len(c_disc.categories) >= 2)
        self.assertIn("Identifiers", str(c_disc))

        a_pol = app.policy_facts(inv)
        self.assertTrue(a_pol.overseas.likely)
        self.assertIn("US", a_pol.overseas.countries)
        self.assertIn("Newsletter Mailer", str(a_pol))

        # Custom Python regime (`pgorm.personal.Regime`)
        class LgpdRegime(personal.Regime):
            name = "lgpd"

            def read_facts(
                self, declaration: personal.DeclarationInfo, facts: dict[str, Any]
            ) -> dict[str, Any]:
                if declaration.kind == "activity" and "hipotese" not in facts:
                    raise p.ConstructionError(
                        f"activity `{declaration.name}` must declare lgpd hipotese"
                    )
                return facts

            def check(self, report: personal.InventoryReport) -> None:
                if not report.subjects:
                    raise p.ConstructionError(
                        "lgpd inventory must declare at least one subject"
                    )

        lgpd_act = p.Activity(
            "lgpd_orders",
            purposes=["fulfilling orders"],
            gate=p.Gate.None_,
            facts={"lgpd": {"hipotese": "execucao_contrato"}},
        )
        lgpd_cat = p.PersonalData(
            "lgpd_contact",
            activity=lgpd_act,
            retain=p.Retain.UntilErasure,
            erase=p.Erase.Null,
            facts={"lgpd": {"sensivel": False}},
        )
        lgpd_hold = p.Hold("lgpd_hold", facts={"lgpd": {"artigo": "16"}})
        lgpd_tbl = p.Model(
            "lgpd_customer",
            {
                "id": p.Column("i64", primary_key=True, subject=CustomerId),
                "name": p.Column("text", nullable=True, personal=lgpd_cat),
            },
        )
        lgpd_inv = personal.Inventory(
            [lgpd_tbl],
            regimes=[LgpdRegime()],
            functions=personal.Functions.Invoker,
            evidence=personal.evidence(years=3, hold=lgpd_hold),
        )
        self.assertEqual(lgpd_inv.regimes, ("lgpd",))
        self.assertIn("lgpd", lgpd_inv.report().activities[0].facts)

        # Invalid custom-regime facts refused at inventory build.
        bad_act = p.Activity(
            "bad_lgpd_act",
            purposes=["fulfilling orders"],
            gate=p.Gate.None_,
            facts={"lgpd": {}},
        )
        bad_cat = p.PersonalData(
            "bad_lgpd_cat",
            activity=bad_act,
            retain=p.Retain.UntilErasure,
            erase=p.Erase.Null,
            facts={"lgpd": {}},
        )
        bad_tbl = p.Model(
            "bad_lgpd_tbl",
            {
                "id": p.Column("i64", primary_key=True, subject=CustomerId),
                "name": p.Column("text", nullable=True, personal=bad_cat),
            },
        )
        with self.assertRaises(p.ConstructionError) as ctx:
            personal.Inventory(
                [bad_tbl],
                regimes=[LgpdRegime()],
                functions=personal.Functions.Invoker,
                evidence=personal.evidence(years=3, hold=lgpd_hold),
            )
        self.assertIn("hipotese", str(ctx.exception))

    # [spec:pgorm:req:python.personal-data/test]
    # [spec:pgorm:req:bindings.personal-gates/test]
    def test_gates_purpose_limitation_and_key_masking(self) -> None:
        member = p.Model(
            "member",
            {
                "id": p.Column("i64", primary_key=True, subject=CustomerId),
                "bakery_id": p.Column("i64", scope=BakeryId),
                "email": p.Column("text", nullable=True, personal=Email),
                "invoice_total": p.Column("i64", nullable=True, personal=InvoiceTotal),
                "issued_at": p.Column("datetime_utc", nullable=True, retain_from=True),
            },
        )

        # Uncontextualized or scope-only statements on gated model refused.
        with self.assertRaises(p.ConstructionError):
            member.find()  # type: ignore[misc]
        with self.assertRaises(p.ConstructionError):
            member.find_for(BakeryId(1))
        with self.assertRaises(p.ConstructionError):
            pl.from_(member)  # type: ignore[arg-type]

        # Whole-model find_for(Newsletter) refused because invoice_total serves Billing only.
        cx_news = BakeryCampaign(bakery=BakeryId(1), activity=Newsletter)
        with self.assertRaises(p.ConstructionError) as ctx:
            member.find_for(cx_news)
        self.assertIn("invoice_total", str(ctx.exception))

        # Selecting only Newsletter-allowed fields succeeds; filtering by Billing field fails.
        ok = member.select_for(cx_news, "id", "email")
        self.assertIn("choices_customer", ok.inspect().sql)
        with self.assertRaises(p.ConstructionError):
            ok.where(member.col("invoice_total") > 0)

        # Two activities in one ScopeContext refused.
        @dataclass(frozen=True)
        class TwoActs(p.ScopeContext):
            a: p.Activity
            b: p.Activity

        with self.assertRaises(p.ConstructionError):
            member.select_for(TwoActs(Orders, Newsletter), "id")

        # PseudonymKey masking and JSON refusal.
        with self.assertRaises(p.ConstructionError):
            personal.PseudonymKey(b"too-short")
        key = personal.PseudonymKey(b"k" * 32)
        self.assertEqual(repr(key), "PseudonymKey(<redacted>)")
        self.assertNotIn("kkkk", repr(key))
        with self.assertRaises(TypeError):
            json.dumps(key)


class LivePersonalData(unittest.IsolatedAsyncioTestCase):
    SCHEMA = "py_personal_live"

    async def asyncSetUp(self) -> None:
        dsn = os.environ.get("PGORM_TEST_DSN") or os.environ.get("DATABASE_URL")
        if not dsn:
            self.skipTest("PGORM_TEST_DSN is not set")
        parts = urlsplit(dsn)
        path = parts.path if parts.path not in ("", "/") else "/postgres"
        query = parts.query
        if "sslmode" not in parse_qs(query):
            query = f"{query}&sslmode=disable" if query else "sslmode=disable"
        dsn = urlunsplit((parts.scheme, parts.netloc, path, query, parts.fragment))
        self.pool = p.Pool(dsn, max_size=4)
        await self.pool.execute(
            p.RawSQL(f"DROP SCHEMA IF EXISTS {self.SCHEMA} CASCADE")
        )
        await self.pool.execute(
            p.RawSQL("DROP SCHEMA IF EXISTS py_personal_layer CASCADE")
        )
        await self.pool.execute(
            p.RawSQL("DROP SCHEMA IF EXISTS py_scoped_layer CASCADE")
        )
        await self.pool.execute(p.RawSQL("CREATE EXTENSION IF NOT EXISTS pgcrypto"))
        await self.pool.execute(p.RawSQL(f"CREATE SCHEMA {self.SCHEMA}"))

    async def asyncTearDown(self) -> None:
        await self.pool.execute(
            p.RawSQL(f"DROP SCHEMA IF EXISTS {self.SCHEMA} CASCADE")
        )
        await self.pool.execute(
            p.RawSQL("DROP SCHEMA IF EXISTS py_personal_layer CASCADE")
        )
        await self.pool.execute(
            p.RawSQL("DROP SCHEMA IF EXISTS py_scoped_layer CASCADE")
        )
        await self.pool.close()

    # [spec:pgorm:req:python.personal-data/test]
    # [spec:pgorm:req:bindings.personal-inventory/test]
    # [spec:pgorm:req:bindings.personal-gates/test]
    # [spec:pgorm:req:bindings.personal-masking/test]
    async def test_full_inventory_lifecycle_gates_and_masking(self) -> None:
        class LiveCustomerId(
            p.Subject[int],
            name="customer",
            label="Customers",
            layer="py_personal_layer",
        ):
            pass

        Customer = p.Model(
            "customer",
            {
                "id": p.Column("i64", primary_key=True, subject=LiveCustomerId),
                "name": p.Column("text", nullable=True, personal=Contact),
                "email": p.Column("text", nullable=True, personal=Email),
                "score": p.Column("i32", nullable=True, personal=DerivedScore),
                "api_token": p.Column("text", nullable=True, classified=PaymentToken),
            },
            schema=self.SCHEMA,
            unique_keys=[{"fields": "email", "name": "customer_email_uniq"}],
        )
        Invoice = p.Model(
            "invoice",
            {
                "id": p.Column("i64", primary_key=True),
                "customer_id": p.Column("i64", subject=LiveCustomerId),
                "issued_at": p.Column("datetime_utc", nullable=True, retain_from=True),
                "total_cents": p.Column("i64", nullable=True, personal=InvoiceTotal),
            },
            schema=self.SCHEMA,
            gated=True,
        )
        Gift = p.Model(
            "gift",
            {
                "id": p.Column("i64", primary_key=True),
                "giver_id": p.Column(
                    "i64", nullable=True, subject=LiveCustomerId, personal=Contact
                ),
                "receiver_id": p.Column(
                    "i64", nullable=True, subject=LiveCustomerId, personal=Contact
                ),
                "card": p.Column(
                    "text",
                    nullable=True,
                    personal=GiftNote,
                    of=p.all_of("giver_id", "receiver_id"),
                ),
            },
            schema=self.SCHEMA,
            gated=True,
        )
        Thread = p.Model(
            "thread",
            {
                "id": p.Column("i64", primary_key=True),
                "customer_id": p.Column("i64", subject=LiveCustomerId),
            },
            schema=self.SCHEMA,
            no_personal_data=True,
        )
        Reply = p.Model(
            "reply",
            {
                "id": p.Column("i64", primary_key=True),
                "thread_id": p.Column("i64"),
                "body": p.Column(
                    "text", nullable=True, personal=Contact, of=p.via(Thread)
                ),
            },
            schema=self.SCHEMA,
            gated=True,
        )
        reply_thread = Reply.belongs_to(
            Thread, from_="thread_id", to="id", on_delete="cascade"
        )

        # Create tables from models.
        for mdl, rels in (
            (Customer, ()),
            (Invoice, ()),
            (Gift, ()),
            (Thread, ()),
            (Reply, (reply_thread,)),
        ):
            ddl = s.from_model(mdl, relations=rels)
            await self.pool.execute(ddl.table)

        inv = personal.Inventory(
            [Customer, Invoice, Gift, Thread, Reply],
            regimes=[gdpr.GDPR, ccpa.CCPA, app.APP],
            functions=personal.Functions.Invoker,
            evidence=personal.evidence(years=3, hold=ConsentRecords),
            restrictable=True,
            access_record="pgorm_audit_role",
        )
        self.assertEqual(inv.completeness(), [])

        # Freeze migrations, verify check_frozen, and apply the personal-data layer.
        with tempfile.TemporaryDirectory() as tmp:
            mig_dir = Path(tmp) / "layer"
            anon_dir = Path(tmp) / "anon"
            acc_dir = Path(tmp) / "acc"
            mig_dir.mkdir()
            anon_dir.mkdir()
            acc_dir.mkdir()

            mig = inv.migration_file("m20260101_000001_personal_layer")
            self.assertTrue(mig.freeze(mig_dir))
            inv.check_frozen(mig_dir)

            anon = inv.anonymizer_file("m20260101_000002_anon")
            self.assertTrue(anon.freeze(anon_dir))
            inv.check_frozen_anonymizer(anon_dir)

            acc = inv.access_record_file("m20260101_000003_access")
            self.assertTrue(acc.freeze(acc_dir))
            inv.check_frozen_access_record(acc_dir)

            # Apply layer migration via batch_execute (avoids global migration ledger clash).
            await self.pool.batch_execute(mig.text)

        # verify() returns no layer/column gaps (only access_record/pgaudit if not installed).
        gaps = await inv.verify(self.pool)
        self.assertFalse(
            any(
                g.kind in ("no_layer", "layer_digest", "missing_column", "column_type")
                for g in gaps
            ),
            gaps,
        )

        await Customer.insert_for(
            Orders,
            {
                "id": 1,
                "name": "Ada Lovelace",
                "email": "ada@example.com",
                "api_token": "tok_secret_123",
            },
        ).execute(self.pool)
        await Customer.insert_for(
            Orders,
            {
                "id": 2,
                "name": "Grace Hopper",
                "email": "grace@example.com",
                "api_token": "tok_secret_456",
            },
        ).execute(self.pool)
        await (
            Customer.update_for(Newsletter, {"score": 99})
            .where(Customer.col("id") == 1)
            .execute(self.pool)
        )
        # Note: Customer 1 hasn't opted in to Newsletter yet, so gated UPDATE touched 0 rows!
        # Let's verify via Orders read.
        rec = (
            await Customer.select_for(Orders, "id", "name", "email", "api_token")
            .where(Customer.col("id") == 1)
            .one(self.pool)
        )

        # Record masking: repr masks personal & classified, values stay plain everywhere else.
        rendered = repr(rec)
        self.assertIn("name=<personal>", rendered)
        self.assertIn("email=<personal>", rendered)
        self.assertIn("api_token=<classified>", rendered)
        self.assertNotIn("Ada Lovelace", rendered)
        self.assertNotIn("ada@example.com", rendered)
        self.assertNotIn("tok_secret_123", rendered)
        self.assertEqual(rec["name"], "Ada Lovelace")
        self.assertEqual(rec["api_token"], "tok_secret_123")
        self.assertEqual(json.loads(json.dumps(dict(rec)))["email"], "ada@example.com")

        # Database error scrubbing + metrics hooks.
        seen_errors: list[str] = []
        seen_sql: list[str] = []

        class SpyCollector(p.NoOpMetrics):
            def record_query_error(
                self, query: p.QueryContext, duration: float, error: p.PgormError
            ) -> None:
                seen_errors.append(
                    str(error) + " " + (getattr(error, "detail", None) or "")
                )
                if query.sql:
                    seen_sql.append(query.sql)

        metered = p.InstrumentedPool(self.pool, SpyCollector())
        with self.assertRaises(p.UniqueViolationError) as err_ctx:
            await Customer.insert_for(
                Orders,
                {"id": 3, "name": "Clone", "email": "ada@example.com"},
            ).execute(metered)
        self.assertNotIn("ada@example.com", err_ctx.exception.detail or "")
        self.assertIn("<personal>", err_ctx.exception.detail or "")
        self.assertTrue(seen_errors)
        self.assertNotIn("ada@example.com", " ".join(seen_errors))
        self.assertNotIn("ada@example.com", " ".join(seen_sql))

        # Gating live: Newsletter is OptIn -> before opt_in, 0 rows visible.
        before = await Customer.select_for(Newsletter, "id", "email").all(self.pool)
        self.assertEqual(before, [])

        # Opt in Customer 1 to Newsletter with choice(statement, by).
        choice_rep = await inv.choice("notice-v1", "ada-self").opt_in(
            self.pool, LiveCustomerId(1), Newsletter
        )
        self.assertEqual(choice_rep.entry.kind, "opt_in")
        self.assertEqual(choice_rep.entry.statement, "notice-v1")
        self.assertNotIn("ada-self", repr(choice_rep.entry))

        after_in = await Customer.select_for(Newsletter, "id", "email").all(self.pool)
        self.assertEqual([r["id"] for r in after_in], [1])

        # Pipeline from_for respects the same gate!
        piped = (
            await pl.from_for(Newsletter, Customer)
            .select(pl.col(Customer, "id"), pl.col(Customer, "email"))
            .all(self.pool)
        )
        self.assertEqual([r["id"] for r in piped], [1])

        # Restriction stops Newsletter (WhenRestricted.Stop), allows Billing (WhenRestricted.Continue).
        await inv.restrict(self.pool, LiveCustomerId(1))
        restricted_rows = await Customer.select_for(Newsletter, "id", "email").all(
            self.pool
        )
        self.assertEqual(restricted_rows, [])
        await inv.unrestrict(self.pool, LiveCustomerId(1))
        unrestricted_rows = await Customer.select_for(Newsletter, "id", "email").all(
            self.pool
        )
        self.assertEqual([r["id"] for r in unrestricted_rows], [1])

        # Disclosure & recipients
        disc = await inv.disclose(
            self.pool,
            LiveCustomerId(1),
            personal.Disclosure(
                Newsletter, Mailer, [Email], source="campaign", authority="consent"
            ),
        )
        self.assertEqual(disc.recipient, "mailer")
        recips = await inv.recipients(self.pool, LiveCustomerId(1))
        self.assertTrue(any(d.recipient == "mailer" for d in recips.disclosed))

        # Insert invoice (held for 5 years), gift (shared by 1 and 2), thread + reply (via).
        now = datetime.now(UTC)
        await Invoice.insert_for(
            Billing, {"id": 10, "customer_id": 1, "issued_at": now, "total_cents": 4200}
        ).execute(self.pool)
        await Gift.insert_for(
            Orders,
            {"id": 20, "giver_id": 1, "receiver_id": 2, "card": "Happy birthday!"},
        ).execute(self.pool)
        await Thread.insert({"id": 30, "customer_id": 1}).execute(self.pool)
        await Reply.insert_for(
            Orders, {"id": 31, "thread_id": 30, "body": "Thank you!"}
        ).execute(self.pool)

        # Billing has WhenRestricted.Continue, so Invoice stays readable under restriction!
        await inv.restrict(self.pool, LiveCustomerId(1))
        invoices_while_restricted = await Invoice.find_for(Billing).all(self.pool)
        self.assertEqual([r["id"] for r in invoices_while_restricted], [10])
        await inv.unrestrict(self.pool, LiveCustomerId(1))

        # Export & GDPR Art. 20(1) portability
        exported = await inv.export(self.pool, LiveCustomerId(1))
        self.assertEqual(exported.subject.name, "customer")
        self.assertNotIn("Ada Lovelace", repr(exported))
        self.assertTrue(any(t.table == "reply" for t in exported.tables))

        portable = gdpr.portable(exported)
        self.assertEqual(portable.choices, ())
        self.assertEqual(portable.disclosures, ())
        # InvoiceTotal rests on LegalObligation (not portable); Contact & Email rest on Contract/Consent!
        portable_tables = {t.table for t in portable.tables}
        self.assertIn("customer", portable_tables)
        self.assertNotIn("invoice", portable_tables)

        # Erase Customer 1 with PseudonymKey:
        # - email pseudonymised (reported in pseudonymised, not erased)
        # - name nulled, reply.body nulled via Thread
        # - invoice.total_cents held for Bookkeeping
        # - gift.card shared (giver_id detached, receiver_id still holds Customer 2)
        key = personal.PseudonymKey(bytes(range(32)))
        erasure = await inv.key(key).erase(self.pool, LiveCustomerId(1))
        by_table = {t.table: t for t in erasure.tables}
        self.assertIn("customer", by_table)
        self.assertTrue(
            any(f.column == "email" for f in by_table["customer"].pseudonymised)
        )
        self.assertFalse(any(f.column == "email" for f in by_table["customer"].erased))
        self.assertTrue(
            any(f.column == "total_cents" for f in by_table["invoice"].held)
        )
        self.assertTrue(any(f.column == "card" for f in by_table["gift"].shared))
        self.assertTrue(any(f.column == "body" for f in by_table["reply"].erased))

        # Erasing Customer 2 detaches the final link on gift.card.
        erasure2 = await inv.key(key).erase(self.pool, LiveCustomerId(2))
        by_table2 = {t.table: t for t in erasure2.tables}
        self.assertTrue(any(f.column == "card" for f in by_table2["gift"].erased))

        # Sweep runs cleanly.
        swept = await inv.key(key).sweep(self.pool, 100)
        self.assertFalse(swept.more)

    # [spec:pgorm:req:python.personal-data/test]
    # [spec:pgorm:req:bindings.personal-inventory/test]
    async def test_scoped_inventory_offboarding(self) -> None:
        class ScopedCustomerId(
            p.Subject[int], name="customer", label="Customers", layer="py_scoped_layer"
        ):
            pass

        Message = p.Model(
            "scoped_msg",
            {
                "id": p.Column("i64", primary_key=True),
                "bakery_id": p.Column("i64", scope=BakeryId),
                "customer_id": p.Column("i64", subject=ScopedCustomerId),
                "body": p.Column("text", personal=WorkspaceMsg),
            },
            schema=self.SCHEMA,
        )
        await self.pool.execute(s.from_model(Message).table)

        inv = personal.Inventory(
            [Message],
            context=BakeryId,
            functions=personal.Functions.Invoker,
            evidence=personal.evidence(years=3, hold=ConsentRecords),
        )
        self.assertEqual(inv.context_scopes, ("BakeryId",))
        await self.pool.batch_execute(
            inv.migration_file("m20260101_000010_scoped").text
        )

        # Plain subject call refused on a scoped inventory.
        with self.assertRaises(p.ConstructionError):
            await inv.export(self.pool, ScopedCustomerId(1))

        await Message.insert_for(
            BakeryId(1), {"id": 1, "customer_id": 100, "body": "Bakery 1 hello"}
        ).execute(self.pool)
        await Message.insert_for(
            BakeryId(2), {"id": 2, "customer_id": 100, "body": "Bakery 2 hello"}
        ).execute(self.pool)

        # export_for only sees Bakery 1; Every(BakeryId) sees both bakeries.
        exp1 = await inv.export_for(self.pool, BakeryId(1), ScopedCustomerId(100))
        self.assertEqual(len(exp1.tables), 1)
        self.assertEqual(exp1.tables[0].rows[0].fields[0].value, "Bakery 1 hello")
        exp_all = await inv.export_for(
            self.pool, p.Every(BakeryId), ScopedCustomerId(100)
        )
        self.assertEqual(len(exp_all.tables[0].rows), 2)

        # export_scope / dispose_scope refuse Every(BakeryId).
        with self.assertRaises(p.ConstructionError):
            await inv.export_scope(self.pool, p.Every(BakeryId))
        with self.assertRaises(p.ConstructionError):
            await inv.dispose_scope(self.pool, p.Every(BakeryId))

        # export_scope & dispose_scope offboard Bakery 1 while preserving Bakery 2.
        scope_exp = await inv.export_scope(self.pool, BakeryId(1))
        self.assertEqual(len(scope_exp.tables[0].rows), 1)
        disposal = await inv.dispose_scope(self.pool, BakeryId(1))
        self.assertEqual(disposal.tables[0].deleted, 1)

        remaining = await Message.find_for(BakeryId(2)).all(self.pool)
        self.assertEqual(len(remaining), 1)
        self.assertEqual(remaining[0]["body"], "Bakery 2 hello")


if __name__ == "__main__":
    unittest.main()
