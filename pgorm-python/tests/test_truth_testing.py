"""Truth testing across every class the installed package defines."""

import importlib
import pkgutil
import unittest

import pgorm as p
from pgorm import (
    _native, app as app_mod, budget as budget_mod, ccpa as ccpa_mod, copy_rows,
    dataloader as dataloader_mod, gdpr as gdpr_mod,
    personal as personal_mod, personal_decl, pipeline as pl, pool_options,
    raw_methods, read_only_views, schema as s,
)
from pgorm.personal import (
    inventory as personal_inv,
    regime as personal_regime,
    reports as personal_reports,
    views as personal_views,
)
from pgorm.schema import changes
from pgorm._registered import disjoints as disjoint_views, entities as views, graphs as graph_views, raw as raw_views, reads as read_views, versions as version_views
from pgorm.codegen import models as codegen_models, source
from pgorm.codegen.types import FieldType
from pgorm.models import (
    Column, Linked, Model, ModelRecord, Related, Relation, active, class_models, clauses, cursors, disjoint_query,
    graphs, model, one_of, projections, record, tree as tree_mod, try_inserts, writes,
)
from pgorm.runtime import PoolStatus

# Classes whose instances keep Python's own truth, grouped by why that is safe.
EXEMPT = {
    # Values: data compared with ==, which answers a Python bool, so `and`,
    # `or` and `if` over them stay ordinary Python. A multirange is false when
    # it holds no range, as any container is.
    p.Value, p.Redacted, p.Range, p.Multirange, p.CreatedRange, p.CreatedMultirange, p.Interval,
    p.TypeName,
    # Rows, models and their write state, and what a write answers: data read
    # after SQL ran. A record or a model is a mapping, false with no fields.
    p.Record, p.Field, p.EntityModel, p.ActiveModel, p.ActiveValue, p.ActiveState,
    p.Change, p.Upserted, p.TryInsertResult, ModelRecord, PoolStatus, views.ModelView, views.ActiveView,
    # A migration's name and status, as a migrator read them from its ledger.
    s.MigrationWithStatus,
    # Pools, connections, transactions and the private native handles under
    # them and under the streams: live resources, not SQL, and true as any
    # open resource is. The streams themselves refuse, since a stream's truth
    # would say nothing of whether rows remain.
    p.Pool, p.ReadOnlyPool, p.InstrumentedPool, p.InstrumentedReadOnlyPool,
    p.Connection, p.ReadOnlyConnection, p.Transaction, p.ReadOnlyTransaction,
    p.MultiPool, p.HookConnection,
    raw_methods.RawStatements, raw_methods.ReadRawStatements,
    read_only_views._PoolReadOnlyMixin, read_only_views._ConnectionReadOnlyMixin,
    _native._Pool, _native._Connection, _native._Transaction, _native._Retrying, _native._Stream,
    _native._HookConnection, _native._PoolShape, pool_options.PoolShape,
    # A COPY's columns and the binary format's two sides: declarations and
    # codecs, not SQL. The row sink refuses, as the streams do.
    p.CopyColumn, p.CopyRowEncoder, p.CopyRowDecoder, p.CopyRowSink, copy_rows.RowCopies, copy_rows.ReadRowCopies,
    _native._CopyIn, _native._CopyOut, _native._Listener, _native._Disjoint,
    _native._DisjointChange, _native._RowDecoder, _native._EntityPages, _native._MetricsAnswer,
    _native._Migrations,
    # The metrics layer's collectors, objects a program writes and hands to a
    # pool, and what a query hook is told about a statement that already ran:
    # `if query.fingerprint:` tests for a fingerprint.
    p.MetricsCollector, p.NoOpMetrics, p.LoggingMetrics, p.QueryContext, p.QueryFingerprint,
    # Query budgets, scoped budgeted connection/pool/transaction handles,
    # reports, request-scoped batch loaders, and declarative include branch
    # descriptors: runtime resources, config/report values, and edge metadata,
    # not executable SQL statements.
    budget_mod.QueryBudget, budget_mod.BudgetPolicy, budget_mod.BudgetReport,
    budget_mod._BudgetExemption, budget_mod._ScopedBudgetPool,
    budget_mod._ScopedBudgetReadOnlyPool, budget_mod._ScopedBudgetConnection,
    budget_mod._ScopedBudgetReadOnlyConnection, budget_mod._ScopedBudgetTransaction,
    budget_mod._ScopedBudgetReadOnlyTransaction,
    _native._QueryBudget, _native._BudgetReport, _native._BudgetExemption,
    dataloader_mod.BatchLoader, tree_mod.TreeBranch,
    # The protocol a migration a program writes satisfies, as a collector
    # satisfies MetricsCollector, handed to a migrator.
    s.Migration,
    # Registrations and declarations, and the native casts a declared column
    # holds: they name what a query reads and are true as any declared object
    # is; the queries they start refuse.
    p.Entity, p.EntityGraph, p.EntityRelation, Model, Column, _native._ModelColumnCasts, Relation,
    Related, Linked, pl.SourceSelection, pl.Binder, p.DbParam,
    model.UniqueKey, model._DeclaredKey, model._ModelMeta, class_models._ModelProp,
    class_models._ModelMethod, class_models._FieldSpec, class_models._Redacted, class_models._Immutable, active.ModelHooks, p.PartialModel, p.FromExpr, p.Skip,
    views.EntityView, graph_views.GraphView, FieldType,
    # The layout the codegen writes source with, and the unkinded set
    # models_from_sql reads, a TypedDict whose instances are dicts: build-time
    # values no query reads.
    source.Code, source.Call, source.Ternary, source.Layout, codegen_models.UnkindedDisjoint,
    p.Disjoint, p.DisjointEntity, disjoint_query._Disjoint,
    p.OneOf, p.OneOfEntity, one_of._OneOf, one_of._Reader, _native._OneOf,
    disjoint_views.DisjointView, disjoint_views.WritableDisjointView, disjoint_views._Decoded,
    # Scopes and the contexts holding them, and their native forms: values a
    # statement is built under, as a declaration is, which name no SQL.
    p.Scope, p.Every, p.ScopeContext, _native._ScopeContext, _native._ModelScopes,
    # Personal-data declarations, closed choices, regime fact records, inventory
    # and frozen report dataclasses: declarations, values and results, not SQL.
    p.Subject, p.Classification, p.Recipient, p.Activity, p.Hold, p.PersonalData,
    p.ClassifiedData, p.RecipientKind, p.Gate, p.WhenRestricted, p.Source, p.Retain,
    p.Erase, p.ColumnLink, personal_decl._ClassificationMeta, personal_decl._Choice,
    personal_decl._OfOption, personal_decl._RetainFrom,
    _native._SubjectDef, _native._ClassificationDef, _native._Level, _native._Retain,
    _native._Period, _native._Erase, _native._ColumnLink, _native._RecipientDef,
    _native._ActivityDef, _native._HoldDef, _native._CategoryDef, _native._ModelGate,
    _native._Disclosure, _native._SubjectExport, _native._Inventory,
    personal_mod.PseudonymKey, personal_views.Functions, personal_views.Evidence,
    personal_views.Disclosure, personal_views.KeyedInventory, personal_views.ChoiceInventory,
    personal_inv.Inventory, personal_regime.BuiltInRegime, personal_regime.DeclarationInfo,
    personal_regime.Regime,
    personal_reports.Gap, personal_reports.Person, personal_reports.ChoiceRecord,
    personal_reports.DisclosureRecord, personal_reports.Disclosed, personal_reports.Recipients,
    personal_reports.ExportedField, personal_reports.ExportedRow, personal_reports.ExportedTable,
    personal_reports.SubjectExport, personal_reports.ErasedField,
    personal_reports.PseudonymisedField, personal_reports.HeldField, personal_reports.SharedField,
    personal_reports.OutsideTable, personal_reports.KeptRecords, personal_reports.ErasedTable,
    personal_reports.ErasureReport, personal_reports.SweptCategory, personal_reports.SweptTable,
    personal_reports.SweptRecords, personal_reports.SweepReport, personal_reports.ChoiceReport,
    personal_reports.ScopeExportTable, personal_reports.ScopeChoiceRecord,
    personal_reports.ScopeDisclosureRecord, personal_reports.ScopeExport,
    personal_reports.DisposedTable, personal_reports.DisposedRecords,
    personal_reports.DisposalReport, personal_reports.Customer,
    personal_reports.ProcessorActivity, personal_reports.CustomerSection,
    personal_reports.ProcessorReport, personal_reports.ReportLevel,
    personal_reports.ReportClassification, personal_reports.ReportTable,
    personal_reports.ReportSubject, personal_reports.ReportActivity,
    personal_reports.ReportRetention, personal_reports.ReportColumn, personal_reports.ReportGate,
    personal_reports.ReportCategory, personal_reports.ReportHold, personal_reports.ReportEvidence,
    personal_reports.ReportScopeColumn, personal_reports.ReportScope,
    personal_reports.InventoryReport,
    gdpr_mod._Choice, gdpr_mod.Basis, gdpr_mod.SpecialCategory, gdpr_mod.SpecialCondition,
    gdpr_mod.Transfer, gdpr_mod.HoldGround, gdpr_mod.RestrictedGround, gdpr_mod.AutomatedGround,
    gdpr_mod.CriminalAuthority, gdpr_mod.Recipient, gdpr_mod.Activity, gdpr_mod.Category,
    gdpr_mod.Hold, gdpr_mod.Ground, gdpr_mod.SubjectEntry, gdpr_mod.CategoryKind,
    gdpr_mod.HoldRecord, gdpr_mod.RetentionRecord, gdpr_mod.ColumnRecord,
    gdpr_mod.CategoryRecord, gdpr_mod.TransferRecord, gdpr_mod.RecipientRecord,
    gdpr_mod.ActivityRecord, gdpr_mod.RegimeRecords, gdpr_mod.Records,
    gdpr_mod.ProcessorCategoryRecord, gdpr_mod.ProcessorActivityRecord,
    gdpr_mod.CustomerProcessorSection, gdpr_mod.RegimeProcessorRecords,
    gdpr_mod.ProcessorRecords,
    ccpa_mod._Choice, ccpa_mod.RecipientKind, ccpa_mod.BusinessPurpose, ccpa_mod.SensitiveUse,
    ccpa_mod.SignificantDecision, ccpa_mod.CategoryKind, ccpa_mod.SensitiveKind,
    ccpa_mod.Exception, ccpa_mod.Recipient, ccpa_mod.Activity, ccpa_mod.Category,
    ccpa_mod.Hold, ccpa_mod.DisclosedRecipient, ccpa_mod.RetentionDisclosure,
    ccpa_mod.CategoryDisclosure, ccpa_mod.SensitiveDisclosure,
    ccpa_mod.SignificantDecisionDisclosure, ccpa_mod.Disclosures,
    app_mod._Choice, app_mod.OverseasGround, app_mod.Relation, app_mod.Purpose,
    app_mod.SensitiveKind, app_mod.SensitiveCollection, app_mod.CollectedFrom,
    app_mod.HoldReason, app_mod.Recipient, app_mod.Activity, app_mod.Category,
    app_mod.Hold, app_mod.PolicyTable, app_mod.PolicyHold, app_mod.PolicyCategory,
    app_mod.PolicyActivity, app_mod.PolicyOverseasRecipient, app_mod.OverseasDisclosure,
    app_mod.PolicyChoiceActivity, app_mod.PolicyChoices, app_mod.PolicyDecisionCategory,
    app_mod.PolicyAutomatedDecision, app_mod.PolicyFacts,
    # The private state a model query, graph, cursor or paginator holds and
    # builds its statements from: data the application never handles, held by
    # a query that refuses.
    clauses.Recipe, clauses.Joined, clauses.Lock, projections.Item, graphs.State, graphs.Table,
    graphs.Edge,
    cursors.Keyed, cursors.Position, cursors.Pageable, record.Source,
}

# Refusing classes only a registered application or a live server can build:
# registered_entities.py, registered_graphs.py, registered_sources.py,
# registered_schema.py, test_listen.py, test_streams.py and test_copy.py
# truth-test their instances.
BUILT_ELSEWHERE = {
    p.EntityColumn, p.EntityQuery, p.EntityUpdate, p.EntityUpdateMany, p.EntityInsert,
    p.EntityInsertMany, p.EntityTryInsert, p.EntityTryInsertMany, p.EntityGraphQuery,
    p.EntityGraphCursor, pl.SelectedSources, s.EntitySchema,
    p.EntityCursor, p.EntityPaginator, p.EntitySelection, read_views.PaginatorView, read_views.CursorView,
    views.QueryView, graph_views.GraphQueryView, graph_views.GraphCursorView,
    version_views.UpdateView, version_views.UpdateManyView, version_views._InsertView,
    version_views.InsertView, version_views.InsertManyView, version_views._TryInsertView,
    version_views.TryInsertView, version_views.TryInsertManyView, p.Notification, p.Listener, p.RowStream,
    p.CopyOutStream, p.CopyRowStream, p.EntityRawQuery, raw_views.RawQueryView,
}

# Bases the model writes share and no program builds: every write refuses
# through the __bool__ they give it, and each is sampled through a write.
BASES = {
    writes._Write, writes._Insert, writes._Guarded, try_inserts._Tried, try_inserts._TriedRows,
    changes._Part, clauses.Clauses,
}


def defined_classes():
    """Every class a module of the package defines or exports."""
    found = set()
    for module in pkgutil.walk_packages(p.__path__, "pgorm."):
        if module.name.endswith("__main__"):
            continue
        for value in vars(importlib.import_module(module.name)).values():
            if isinstance(value, type) and value.__module__.split(".")[0] == "pgorm":
                found.add(value)
    # An exception is true as every Python exception is; it carries no SQL.
    return {kind for kind in found if not issubclass(kind, BaseException)}


def statement_samples():
    table, source = p.Table("account"), p.Table("staged")
    query = p.select(p.col("id")).from_(table)
    pending = p.merge(table, source, table.col("id") == source.col("id"))
    rows = p.FrameType.Rows
    ranked = p.window_function("rank")
    return [
        table, query, p.insert(table), p.update(table), p.delete(table), p.RawSQL("SELECT 1"),
        query.inspect(), pending, pending.when_matched(p.MergeAction.delete()),
        p.TableFunction(p.call("generate_series", 1, 3)),
        p.TableFunction(p.call("generate_series", 1, 3)).alias("series"),
        p.GroupingElement.empty(), p.Join.Inner, p.SampleMethod.Bernoulli,
        p.LockStrength.Update, p.LockWait.Nowait,
        p.With("recent", query), p.ReturningRow.Old, p.SearchOrder.Depth,
        p.Search(p.SearchOrder.Breadth, p.col("id"), "ord"), p.Cycle(p.col("id"), "looped", "path"),
        p.Conflict.on_constraint("account_pkey"),
        p.Conflict.do_nothing(), p.Conflict.on("id"), p.Conflict.on("id").do_select(),
        p.Conflict.on("id").update("name"),
        p.MergeAction.delete(), p.Overriding.SystemValue,
        p.MergeAction.update("name", "x"), p.MergeAction.insert("id", 1),
        rows, p.FrameExclusion.Ties, rows.preceding(1), rows.current_row(), rows.following(1),
        rows.preceding(1).and_current_row(), p.Window(), p.ExtendedWindow("w"),
        ranked, ranked.over(p.Window()),
        p.CopyFrom(table, "text"), p.CopyTo(table, "csv"),
    ]


def expression_samples():
    expression = p.col("id") > 1
    return [
        expression, p.Condition.all(expression), expression.as_("big"), expression.asc(),
        p.LikeExpr("a%"), p.Direction.Asc, p.Nulls.First, p.format_json(p.col("doc")),
        p.JsonKind.Object, p.JsonExistsBehavior.Error, p.JsonValueBehavior.Null,
        p.JsonQueryBehavior.Null, p.JsonDefault("x"), p.JsonTableBehavior.Empty,
        p.JsonTableColumn.ordinality("n"), p.any_(p.col("ids")),
        p.case_when(expression, 1), p.case_of(p.col("id")), p.case_of(p.col("id")).when(1, 2),
        _native._DeclaredColumn(p.col("id")),
    ]


def other_samples():
    table = p.Table("items")
    model = Model("items", {"id": Column("i32", primary_key=True)})
    return [
        s.DataType("integer"), s.ColumnDef("id", "integer"), s.create_table(table),
        s.migration_file("m20260101_000001_create_items", [s.create_table(table)]),
        s.SqlMigration("m20260101_000001_create_items", "CREATE TABLE items (id integer)"),
        s.Migrations([]), s.MigrationStatus.Pending,
        s.create_index(table, "id"), s.drop_table(table), s.create_domain("d", "integer"),
        s.alter_table(table), s.alter_table(table).drop_column("id"), s.create_type("t"),
        s.alter_type("t"), s.alter_type("t").drop_attribute("a"),
        s.alter_type("t").rename_attribute("a", "b"), s.alter_domain("d"),
        s.create_sequence("q"), s.alter_sequence("q"), s.alter_sequence("q").restart(),
        s.create_view(table, p.select(p.col("id")).from_(table)),
        s.create_recursive_view(table, "id", p.select(p.col("id")).from_(table)),
        s.create_materialized_view(table, p.select(p.col("id")).from_(table)),
        s.create_table_as(table, p.select(p.col("id")).from_(table)),
        pl.from_(table), pl.col("items", "id"), pl.from_(table).group(pl.col("items", "id")),
        pl.Over(), pl.source(table),
        model.col("id"), model.find(), model.delete(), model.insert({"id": 1}), model.insert_many([]),
        model.update({"id": 2}), model.insert({"id": 1}).returning("id"),
        model.graph(), model.find().cursor("id"), model.find().paginate(2), pl.from_(model).into_tuple(),
        model.find().select_only(), model.find().into_tuple(),
        model.find_by_statement(p.RawSQL("SELECT 1")), p.from_statement(p.RawSQL("SELECT 1")),
        model.active({"id": 1}),
        model.insert({"id": 1}).on_conflict_do_nothing(), model.insert_many([]).on_empty_do_nothing(),
        model.insert({"id": 1}).on_empty_do_nothing().returning(),
        model.insert_many([{"id": 1}]).on_conflict_do_nothing().returning("id"),
        p.db_function("truth_fn"), p.db_function("truth_fn").prepare(),
        *disjoint_samples(),
    ]


def disjoint_samples():
    kind = p.TypeName("item_kind", schema="app")
    base = Model(
        "items",
        {"id": Column("i32", primary_key=True), "kind": Column(kind, values=["plain"])},
        schema="app",
    )
    items = p.Disjoint("item", base, {"plain": None}, schema_name="app")
    query = items.find()
    change = s.add_disjoint_kind(items, "plain")
    return [
        query, query.cursor("id"), query.paginate(2), items.insert({}, "plain"),
        change, change.steps[0], s.DisjointGap("plain", p.Table("items")),
    ]


class TruthTesting(unittest.TestCase):
    # [spec:pgorm:req:python.truth-testing+5/test]
    def test_every_query_class_refuses_truth_testing(self):
        samples = statement_samples() + expression_samples() + other_samples()
        for sample in samples:
            with self.subTest(sample=sample), self.assertRaises(p.ConstructionError):
                bool(sample)
        # A class the package adds must refuse and be sampled above, or be
        # listed as exempt with its reason, so none evaluates as true unnoticed.
        defined = defined_classes()
        sampled = {type(sample) for sample in samples}
        self.assertEqual(defined - sampled - EXEMPT - BUILT_ELSEWHERE - BASES, set())
        for base in BASES:
            with self.subTest(base=base):
                self.assertIn(base, defined)
                self.assertTrue(any(issubclass(kind, base) for kind in sampled))
        self.assertEqual((EXEMPT | BUILT_ELSEWHERE) - defined, set())
        self.assertEqual(sampled & EXEMPT, set())
        for kind in BUILT_ELSEWHERE:
            with self.subTest(kind=kind):
                self.assertTrue(
                    any("__bool__" in vars(own) for own in kind.__mro__ if own.__module__.startswith("pgorm"))
                )

    # [spec:pgorm:req:python.truth-testing+5/test]
    def test_exempt_values_keep_python_truth(self):
        self.assertTrue(p.Value(0))
        self.assertFalse(p.Multirange([]))
        self.assertTrue(p.Multirange([p.Range(1, 2)]))
        self.assertTrue(p.ConstructionError("refused"))


if __name__ == "__main__":
    unittest.main()
