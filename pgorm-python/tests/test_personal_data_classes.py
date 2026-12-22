"""Personal and classified data declarations on class-form ``pgorm.Model``
subclasses (`python.personal-data-classes`)."""

from __future__ import annotations

import os
import tempfile
import unittest
import uuid
from datetime import UTC, datetime
from pathlib import Path
from typing import Annotated

import pgorm as p
from pgorm import gdpr, personal
from pgorm import schema as s

SCHEMA = "python_personal_classes"


class EducatorId(
    p.Subject[uuid.UUID],
    name="educator",
    label="Educators",
    layer="python_personal_classes_layer",
):
    pass


class CustomerId(
    p.Subject[int],
    name="customer",
    label="Customers",
    layer="python_personal_classes_layer",
):
    pass


class Sensitivity(p.Classification):
    INTERNAL = "Internal"
    CONFIDENTIAL = "Confidential"
    RESTRICTED = "Restricted"


Hosting = p.Recipient(
    "hosting",
    kind=p.RecipientKind.Processor,
    countries=["DE"],
    gdpr=gdpr.Recipient(),
)
Recruitment = p.Activity(
    "recruitment",
    purposes=["reviewing educator applications"],
    recipients=[Hosting],
    gate=p.Gate.None_,
    gdpr=gdpr.Activity(basis=gdpr.Basis.Contract, direct_marketing=False),
)
Newsletter = p.Activity(
    "newsletter",
    purposes=["sending updates"],
    recipients=[Hosting],
    gate=p.Gate.OptIn,
    gdpr=gdpr.Activity(basis=gdpr.Basis.Consent, direct_marketing=True),
)
EvidenceHold = p.Hold(
    "evidence_hold",
    label="Accountability records",
    gdpr=gdpr.Hold(ground=gdpr.HoldGround.LegalClaims),
)
Bookkeeping = p.Hold(
    "bookkeeping",
    label="Bookkeeping law",
    gdpr=gdpr.Hold(ground=gdpr.HoldGround.LegalObligation),
)

CvAnswer = p.PersonalData(
    "cv_answer",
    label="CV answers",
    activity=Recruitment,
    retain=p.Retain.UntilErasure,
    erase=p.Erase.Null,
    level=Sensitivity.CONFIDENTIAL,
    gdpr=gdpr.Category(),
)
Email = p.PersonalData(
    "email",
    label="Email address",
    activity=[Recruitment, Newsletter],
    retain=p.Retain.UntilErasure,
    erase=p.Erase.Pseudonymise,
    level=Sensitivity.CONFIDENTIAL,
    gdpr=gdpr.Category(),
)
MessageBody = p.PersonalData(
    "message_body",
    label="Message body",
    activity=Recruitment,
    retain=p.retain_for(years=2, from_="created_at"),
    erase=p.replace("[erased]"),
    hold=Bookkeeping,
    level=Sensitivity.CONFIDENTIAL,
    gdpr=gdpr.Category(),
)
ApiSecret = p.ClassifiedData(
    "api_secret",
    label="API secret",
    retain=p.Retain.UntilDeleted,
    erase=p.Erase.Null,
    level=Sensitivity.RESTRICTED,
)


class Educator(p.Model, table="educator", schema=SCHEMA):
    id: Annotated[EducatorId, p.key()]
    email: Annotated[str | None, Email]
    api_secret: Annotated[str | None, ApiSecret]


class CvAnswerModel(p.Model, table="cv_answer", schema=SCHEMA):
    id: Annotated[int, p.key()]
    educator_id: EducatorId
    qualifications: Annotated[str | None, CvAnswer]


class CvAttachment(p.Model, table="cv_attachment", schema=SCHEMA):
    id: Annotated[int, p.key()]
    answer_id: int
    filename: Annotated[str | None, CvAnswer, p.of(p.via(CvAnswerModel))]


class Message(p.Model, table="message", schema=SCHEMA):
    id: Annotated[int, p.key()]
    sender_id: Annotated[EducatorId | None, CvAnswer]
    recipient_id: Annotated[EducatorId | None, CvAnswer]
    sender_note: Annotated[str | None, CvAnswer, p.of("sender_id")]
    shared_body: Annotated[
        str | None,
        MessageBody,
        p.of(p.all_of("sender_id", "recipient_id")),
    ]
    quick_alert: Annotated[
        str | None,
        CvAnswer,
        p.of(p.any_of("sender_id", "recipient_id")),
    ]
    sent_at: Annotated[datetime | None, p.retain_from]


class EducatorLog(
    p.Model, table="educator_log", schema=SCHEMA, no_personal_data=True
):
    id: Annotated[int, p.key()]
    educator_id: EducatorId
    event: str


class CampaignMember(p.Model, table="campaign_member", schema=SCHEMA, gated=True):
    id: Annotated[int, p.key()]
    educator_id: EducatorId
    label: Annotated[
        str | None,
        Email,
        p.column(personal_label="Campaign email"),
    ]


cv_attachment_answer = CvAttachment.belongs_to(
    CvAnswerModel, from_="answer_id", to="id"
)


def build_class_inventory() -> tuple[personal.Inventory, dict[str, type[p.Model]]]:
    inv = personal.Inventory(
        [
            Educator,
            CvAnswerModel,
            CvAttachment,
            Message,
            EducatorLog,
            CampaignMember,
        ],
        regimes=[gdpr.GDPR],
        functions=personal.Functions.Invoker,
        evidence=personal.evidence(years=6, hold=EvidenceHold),
    )
    return inv, {
        "educator": Educator,
        "cv_answer": CvAnswerModel,
        "cv_attachment": CvAttachment,
        "message": Message,
        "educator_log": EducatorLog,
        "campaign_member": CampaignMember,
    }


def build_object_inventory() -> (
    tuple[personal.Inventory, dict[str, p.Model], p.Relation]
):
    educator = p.Model(
        "educator",
        {
            "id": p.Column("uuid", primary_key=True, subject=EducatorId),
            "email": p.Column("text", nullable=True, personal=Email),
            "api_secret": p.Column("text", nullable=True, classified=ApiSecret),
        },
        schema=SCHEMA,
    )
    cv_answer = p.Model(
        "cv_answer",
        {
            "id": p.Column("i64", primary_key=True),
            "educator_id": p.Column("uuid", subject=EducatorId),
            "qualifications": p.Column("text", nullable=True, personal=CvAnswer),
        },
        schema=SCHEMA,
    )
    cv_attachment = p.Model(
        "cv_attachment",
        {
            "id": p.Column("i64", primary_key=True),
            "answer_id": p.Column("i64"),
            "filename": p.Column(
                "text",
                nullable=True,
                personal=CvAnswer,
                of=p.via(cv_answer),
            ),
        },
        schema=SCHEMA,
    )
    message = p.Model(
        "message",
        {
            "id": p.Column("i64", primary_key=True),
            "sender_id": p.Column(
                "uuid", nullable=True, subject=EducatorId, personal=CvAnswer
            ),
            "recipient_id": p.Column(
                "uuid", nullable=True, subject=EducatorId, personal=CvAnswer
            ),
            "sender_note": p.Column(
                "text", nullable=True, personal=CvAnswer, of="sender_id"
            ),
            "shared_body": p.Column(
                "text",
                nullable=True,
                personal=MessageBody,
                of=p.all_of("sender_id", "recipient_id"),
            ),
            "quick_alert": p.Column(
                "text",
                nullable=True,
                personal=CvAnswer,
                of=p.any_of("sender_id", "recipient_id"),
            ),
            "sent_at": p.Column("datetime_utc", nullable=True, retain_from=True),
        },
        schema=SCHEMA,
    )
    educator_log = p.Model(
        "educator_log",
        {
            "id": p.Column("i64", primary_key=True),
            "educator_id": p.Column("uuid", subject=EducatorId),
            "event": p.Column("text"),
        },
        schema=SCHEMA,
        no_personal_data=True,
    )
    campaign_member = p.Model(
        "campaign_member",
        {
            "id": p.Column("i64", primary_key=True),
            "educator_id": p.Column("uuid", subject=EducatorId),
            "label": p.Column(
                "text",
                nullable=True,
                personal=Email,
                personal_label="Campaign email",
            ),
        },
        schema=SCHEMA,
        gated=True,
    )

    cv_attachment_rel = cv_attachment.belongs_to(cv_answer, from_="answer_id", to="id")

    inv = personal.Inventory(
        [
            educator,
            cv_answer,
            cv_attachment,
            message,
            educator_log,
            campaign_member,
        ],
        regimes=[gdpr.GDPR],
        functions=personal.Functions.Invoker,
        evidence=personal.evidence(years=6, hold=EvidenceHold),
    )
    return (
        inv,
        {
            "educator": educator,
            "cv_answer": cv_answer,
            "cv_attachment": cv_attachment,
            "message": message,
            "educator_log": educator_log,
            "campaign_member": campaign_member,
        },
        cv_attachment_rel,
    )


class PersonalDataClassModels(unittest.TestCase):
    # [spec:pgorm:req:python.personal-data-classes/test]    class models lower to the exact same TableShape, digest, migration SQL and completeness as object-form models
    def test_class_and_object_forms_match(self) -> None:
        cls_inv, cls_models = build_class_inventory()
        obj_inv, obj_models, obj_cv_rel = build_object_inventory()

        self.assertEqual(cls_inv.completeness(), [])
        self.assertEqual(cls_inv.digest, obj_inv.digest)
        self.assertEqual(
            cls_inv.migration_file("m20260101_000001_layer").text,
            obj_inv.migration_file("m20260101_000001_layer").text,
        )
        self.assertEqual(str(cls_inv.report()), str(obj_inv.report()))
        self.assertEqual(str(gdpr.records(cls_inv)), str(gdpr.records(obj_inv)))

        for name in cls_models:
            with self.subTest(table=name):
                self.assertEqual(
                    cls_models[name].describe(),
                    obj_models[name].describe(),
                )
                cls_rels = (cv_attachment_answer,) if name == "cv_attachment" else ()
                obj_rels = (obj_cv_rel,) if name == "cv_attachment" else ()
                self.assertEqual(
                    s.from_model(cls_models[name], relations=cls_rels).table.inspect().sql,
                    s.from_model(obj_models[name], relations=obj_rels).table.inspect().sql,
                )

    # [spec:pgorm:req:python.personal-data-classes/test]    class-form personal-data declarations produce the exact same refusals as the object form
    def test_refusals_match_object_form(self) -> None:
        def message_of(fn: object) -> str:
            assert callable(fn)
            with self.assertRaises(p.ConstructionError) as raised:
                fn()
            return str(raised.exception)

        def obj_two_subjects() -> None:
            p.Model(
                "msg",
                {
                    "id": p.Column("i64", primary_key=True),
                    "a": p.Column("uuid", subject=EducatorId),
                    "b": p.Column("uuid", subject=EducatorId),
                    "body": p.Column("text", personal=CvAnswer),
                },
            )

        def cls_two_subjects() -> None:
            class Msg(p.Model, table="msg"):
                id: Annotated[int, p.key()]
                a: EducatorId
                b: EducatorId
                body: Annotated[str, CvAnswer]

        self.assertEqual(message_of(cls_two_subjects), message_of(obj_two_subjects))

        def obj_no_subject() -> None:
            p.Model(
                "orphan",
                {
                    "id": p.Column("i64", primary_key=True),
                    "body": p.Column("text", personal=CvAnswer),
                },
            )

        def cls_no_subject() -> None:
            class Orphan(p.Model, table="orphan"):
                id: Annotated[int, p.key()]
                body: Annotated[str, CvAnswer]

        self.assertEqual(message_of(cls_no_subject), message_of(obj_no_subject))

        def obj_opt_out_with_personal() -> None:
            p.Model(
                "bad_opt_out",
                {
                    "id": p.Column("uuid", primary_key=True, subject=EducatorId),
                    "body": p.Column("text", personal=CvAnswer),
                },
                no_personal_data=True,
            )

        def cls_opt_out_with_personal() -> None:
            class BadOptOut(p.Model, table="bad_opt_out", no_personal_data=True):
                id: Annotated[EducatorId, p.key()]
                body: Annotated[str, CvAnswer]

        self.assertEqual(
            message_of(cls_opt_out_with_personal),
            message_of(obj_opt_out_with_personal),
        )

        def obj_two_clocks() -> None:
            p.Model(
                "two_clocks",
                {
                    "id": p.Column("uuid", primary_key=True, subject=EducatorId),
                    "c1": p.Column("datetime_utc", retain_from=True),
                    "c2": p.Column("datetime_utc", retain_from=True),
                    "body": p.Column("text", personal=MessageBody),
                },
            )

        def cls_two_clocks() -> None:
            class TwoClocks(p.Model, table="two_clocks"):
                id: Annotated[EducatorId, p.key()]
                c1: Annotated[datetime, p.retain_from]
                c2: Annotated[datetime, p.retain_from]
                body: Annotated[str, MessageBody]

        self.assertEqual(message_of(cls_two_clocks), message_of(obj_two_clocks))

        def obj_both_kinds() -> None:
            p.Model(
                "both_kinds",
                {
                    "id": p.Column("uuid", primary_key=True, subject=EducatorId),
                    "x": p.Column("text", personal=CvAnswer, classified=ApiSecret),
                },
            )

        def cls_both_kinds() -> None:
            class BothKinds(p.Model, table="both_kinds"):
                id: Annotated[EducatorId, p.key()]
                x: Annotated[str, CvAnswer, ApiSecret]

        self.assertEqual(message_of(cls_both_kinds), message_of(obj_both_kinds))

        def obj_classified_of() -> None:
            p.Model(
                "cls_of",
                {
                    "id": p.Column("uuid", primary_key=True, subject=EducatorId),
                    "tok": p.Column("text", classified=ApiSecret, of="id"),
                },
            )

        def cls_classified_of() -> None:
            class ClsOf(p.Model, table="cls_of"):
                id: Annotated[EducatorId, p.key()]
                tok: Annotated[str, ApiSecret, p.of("id")]

        self.assertEqual(message_of(cls_classified_of), message_of(obj_classified_of))

    # [spec:pgorm:req:python.personal-data-classes/test]    duplicate metadata, bare links, and invalid of() arguments are refused
    def test_class_specific_refusals(self) -> None:
        with self.assertRaises(TypeError):
            p.of(123)  # type: ignore[arg-type]

        with self.assertRaises(TypeError):
            p.of(None)  # type: ignore[arg-type]

        with self.assertRaises(TypeError):
            p.retain_from()  # type: ignore[operator]

        with self.assertRaises(p.ConstructionError):

            class BareLink(p.Model, table="bare_link"):
                id: Annotated[int, p.key()]
                a: EducatorId
                b: EducatorId
                body: Annotated[str, CvAnswer, p.all_of("a", "b")]

        with self.assertRaises(p.ConstructionError):

            class DuplicateCategory(p.Model, table="dup_cat"):
                id: Annotated[EducatorId, p.key()]
                body: Annotated[str, CvAnswer, Email]

        with self.assertRaises(p.ConstructionError):

            class DuplicateOf(p.Model, table="dup_of"):
                id: Annotated[int, p.key()]
                a: EducatorId
                b: EducatorId
                body: Annotated[str, CvAnswer, p.of("a"), p.of("b")]

        with self.assertRaises(p.ConstructionError):

            class ConflictingSubject(p.Model, table="conflict_subj"):
                id: Annotated[EducatorId, p.key(), p.column(subject=CustomerId)]

    # [spec:pgorm:req:python.personal-data-classes/test]    class model instances mask personal and classified fields in repr
    def test_class_instance_masking(self) -> None:
        class Profile(p.Model, table="profile"):
            id: Annotated[EducatorId, p.key()]
            email: Annotated[str | None, Email]
            secret: Annotated[str | None, ApiSecret]

        uid = uuid.uuid4()
        inst = Profile(id=EducatorId(uid), email="ada@example.com", secret="sk_live_1")
        text = repr(inst)
        self.assertIn("email=<personal>", text)
        self.assertIn("secret=<classified>", text)
        self.assertNotIn("ada@example.com", text)
        self.assertNotIn("sk_live_1", text)
        self.assertEqual(inst.email, "ada@example.com")
        self.assertEqual(inst.secret, "sk_live_1")


class PersonalDataClassModelsLive(unittest.IsolatedAsyncioTestCase):
    async def asyncSetUp(self) -> None:
        self.pool = p.Pool(os.environ["PGORM_TEST_DSN"], max_size=2)
        await self.pool.execute(p.RawSQL("CREATE EXTENSION IF NOT EXISTS pgcrypto"))
        await self.pool.execute(p.RawSQL(f"DROP SCHEMA IF EXISTS {SCHEMA} CASCADE"))
        await self.pool.execute(
            p.RawSQL("DROP SCHEMA IF EXISTS python_personal_classes_layer CASCADE")
        )
        await self.pool.execute(p.RawSQL(f"CREATE SCHEMA {SCHEMA}"))

    async def asyncTearDown(self) -> None:
        await self.pool.execute(p.RawSQL(f"DROP SCHEMA IF EXISTS {SCHEMA} CASCADE"))
        await self.pool.execute(
            p.RawSQL("DROP SCHEMA IF EXISTS python_personal_classes_layer CASCADE")
        )
        await self.pool.close()

    # [spec:pgorm:req:python.personal-data-classes/test]    class models execute live migration, verify, gated reads, export, and erasure
    async def test_live_lifecycle(self) -> None:
        inv, _ = build_class_inventory()

        for model in (
            Educator,
            CvAnswerModel,
            Message,
            EducatorLog,
            CampaignMember,
        ):
            await self.pool.execute(s.from_model(model).table)
        await self.pool.execute(
            s.from_model(CvAttachment, relations=[cv_attachment_answer]).table
        )

        with tempfile.TemporaryDirectory() as directory:
            mig = inv.migration_file("m20260101_000001_personal_classes")
            self.assertTrue(mig.freeze(Path(directory)))
            inv.check_frozen(directory)
            await self.pool.batch_execute(mig.text)

        self.assertEqual(await inv.verify(self.pool), [])

        uid1 = uuid.uuid4()
        uid2 = uuid.uuid4()
        ed1 = Educator(
            id=EducatorId(uid1),
            email="ada@school.test",
            api_secret="tok_secret_1",
        )
        await Educator.insert_for(Recruitment, ed1).execute(self.pool)
        await Educator.insert_for(
            Recruitment,
            {"id": uid2, "email": "grace@school.test", "api_secret": "tok_secret_2"},
        ).execute(self.pool)
        await CvAnswerModel.insert_for(
            Recruitment,
            {"id": 10, "educator_id": EducatorId(uid1), "qualifications": "MSc CS"},
        ).execute(self.pool)
        await CvAttachment.insert_for(
            Recruitment,
            {"id": 100, "answer_id": 10, "filename": "cv.pdf"},
        ).execute(self.pool)
        await Message.insert_for(
            Recruitment,
            {
                "id": 1,
                "sender_id": EducatorId(uid1),
                "recipient_id": EducatorId(uid2),
                "sender_note": "private note",
                "shared_body": "hello grace",
                "quick_alert": "ping",
                "sent_at": datetime(2025, 1, 1, tzinfo=UTC),
            },
        ).execute(self.pool)
        await EducatorLog.insert(
            {"id": 1, "educator_id": EducatorId(uid1), "event": "signed_in"}
        ).execute(self.pool)

        row = await Educator.find_by_key_for(Recruitment, {"id": EducatorId(uid1)}).one(
            self.pool
        )
        self.assertIn("email=<personal>", repr(row))
        self.assertIn("api_secret=<classified>", repr(row))
        self.assertNotIn("ada@school.test", repr(row))

        self.assertEqual(
            await Educator.select_for(Newsletter, "id", "email").all(self.pool), []
        )
        await inv.choice("v1", "ada").opt_in(self.pool, EducatorId(uid1), Newsletter)
        opted = await Educator.select_for(Newsletter, "id", "email").all(self.pool)
        self.assertEqual([r["id"] for r in opted], [uid1])

        exported = await inv.export(self.pool, EducatorId(uid1))
        self.assertEqual(exported.subject.name, "educator")
        table_names = {t.table for t in exported.tables}
        self.assertIn("educator", table_names)
        self.assertIn("cv_answer", table_names)
        self.assertIn("cv_attachment", table_names)
        self.assertIn("message", table_names)

        key = personal.PseudonymKey(bytes(range(32)))
        report = await inv.key(key).erase(self.pool, EducatorId(uid1))
        by_table = {t.table: t for t in report.tables}
        self.assertTrue(any(f.column == "email" for f in by_table["educator"].pseudonymised))
        self.assertTrue(
            any(f.column == "qualifications" for f in by_table["cv_answer"].erased)
        )
        self.assertTrue(
            any(f.column == "filename" for f in by_table["cv_attachment"].erased)
        )
        self.assertTrue(
            any(f.column == "sender_note" for f in by_table["message"].erased)
        )
        self.assertTrue(
            any(f.column == "quick_alert" for f in by_table["message"].erased)
        )
        self.assertTrue(
            any(f.column == "shared_body" for f in by_table["message"].shared)
        )


if __name__ == "__main__":
    unittest.main()
