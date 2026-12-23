"""Type-check this consumer against the installed generated application stubs."""

from dataclasses import dataclass
from decimal import Decimal
from typing import assert_type
from pgorm import Connection, Interval, Scope, ScopeContext
from pgorm import OneOfEntity
from pgorm.pipeline import SourceSelection
from pgorm.app import (
    AccountWithNote,
    AccountWithNoteRow,
    LabelTarget,
    Deliveries,
    DeliveriesRow,
    Delivery,
    Offers,
    OffersRow,
    Parcel,
    Account,
    AccountActive,
    AccountModel,
    AccountNotes,
    AccountOnly,
    IntervalSpan,
    IntervalSpanActive,
    IntervalSpanModel,
    NoteModel,
    RequiredNotes,
    ScopedCompany,
    ScopedCompanyModel,
    ScopedCompanyNotes,
    ScopedNote,
    ScopedNoteModel,
    StockLine,
    StockLineActive,
    StockLineModel,
)


async def consumer(connection: Connection) -> None:
    active = Account.active().set_id(1).set_display_name("Nora").set_note(None)
    assert_type(active, AccountActive)
    model = await active.insert(connection)
    assert_type(model, AccountModel)
    assert_type(model.id, int)
    assert_type(model.display_name, str)
    assert_type(model.note, str | None)
    assert_type(model.mood, str)
    assert_type(model.into_active(), AccountActive)
    assert_type(model.with_value("note", "local"), AccountModel)
    assert_type(await Account.find().all(connection), list[AccountModel])
    assert_type(await Account.insert(active).returning_model(connection), AccountModel)
    batch = Account.insert(active).add(active).add_many([active])
    assert_type(await batch.returning_models(connection), list[AccountModel])
    assert_type(await Account.insert_many([active]).execute(connection), int)
    assert_type(await Account.find().optional(connection), AccountModel | None)
    assert_type(
        await AccountNotes.find().all(connection),
        list[tuple[AccountModel, NoteModel | None]],
    )
    assert_type(
        await AccountNotes.find().cursor("id").first(2).all(connection),
        list[tuple[AccountModel, NoteModel | None]],
    )
    assert_type(
        await RequiredNotes.find().all(connection), list[tuple[AccountModel, NoteModel]]
    )
    assert_type(await AccountOnly.find().optional(connection), AccountModel | None)
    span = await IntervalSpan.find().one(connection)
    assert_type(span, IntervalSpanModel)
    assert_type(span.months, Interval)
    assert_type(span.maybe, Interval | None)
    assert_type(span.history, list[Interval])
    assert_type(span.budgets, list[Interval] | None)
    assert_type(
        IntervalSpan.active().set_months(Interval(1)).set_budgets(None),
        IntervalSpanActive,
    )
    line = await StockLine.find().one(connection)
    assert_type(line, StockLineModel)
    assert_type(line.qty, int | None)
    assert_type(line.small, int)
    assert_type(line.codes, list[str])
    assert_type(line.labels, list[str] | None)
    assert_type(line.amount, Decimal)
    assert_type(StockLine.active().set_qty(None).set_small(1), StockLineActive)
    delivered = await Deliveries.insert(
        Delivery.active().set_label("box"), "parcel", Parcel.active().set_weight_g(1)
    ).returning_model(connection)
    assert_type(delivered, DeliveriesRow)
    assert_type(await Deliveries.find().kind("parcel").all(connection), list[DeliveriesRow])
    assert_type(await Offers.find().all(connection), list[OffersRow])
    assert_type(LabelTarget, OneOfEntity)
    assert_type(AccountWithNote, SourceSelection)
    row: AccountWithNoteRow = (None, None)
    assert_type(row[1], NoteModel | None)
    class CompanyId(Scope[int]):
        pass

    class UserId(Scope[int]):
        pass

    @dataclass(frozen=True)
    class Request(ScopeContext):
        company: CompanyId
        user: UserId

    cx = Request(CompanyId(1), UserId(10))
    assert_type(
        await ScopedCompany.find_for(cx).all(connection), list[ScopedCompanyModel]
    )
    assert_type(await ScopedNote.find_for(cx).all(connection), list[ScopedNoteModel])
    assert_type(
        await ScopedCompanyNotes.find_for(cx, aliases=["n"]).all(connection),
        list[tuple[ScopedCompanyModel, ScopedNoteModel | None]],
    )
