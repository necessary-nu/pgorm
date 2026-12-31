// Tests for findByIds, Linked.load, loadPaired, and attach in pgorm-napi.

import assert from "node:assert/strict";
import { after, before, test } from "node:test";

import {
  ConstructionError,
  Pool,
  QueryBudget,
  ReadOnlyPool,
  column,
  model,
  scope,
} from "../lib/index.js";
import { scratchDatabase } from "./support.ts";

let database: { dsn: string; drop(): Promise<void> } | undefined;
let pool: Pool | undefined;
let roPool: ReadOnlyPool | undefined;

before(async () => {
  database = await scratchDatabase("pgorm_napi_batch_prim");
  pool = new Pool(database.dsn, { maxSize: 2 });
  roPool = new ReadOnlyPool(database.dsn, { maxSize: 2 });
  await pool.batchExecute(`
    CREATE TABLE orgs (id INT PRIMARY KEY, name TEXT NOT NULL);
    CREATE TABLE teams (id INT PRIMARY KEY, org_id INT NOT NULL, tenant_id INT NOT NULL, name TEXT NOT NULL);
    CREATE TABLE members (id INT PRIMARY KEY, team_id INT NOT NULL, name TEXT NOT NULL);
    CREATE TABLE tags (id INT PRIMARY KEY, label TEXT NOT NULL);
    CREATE TABLE member_tags (member_id INT NOT NULL, tag_id INT NOT NULL, PRIMARY KEY (member_id, tag_id));
    CREATE TABLE memberships (tenant_id INT NOT NULL, user_id INT NOT NULL, role TEXT NOT NULL, PRIMARY KEY (tenant_id, user_id));
    INSERT INTO orgs VALUES (1, 'Acme'), (2, 'Beta'), (3, 'Empty');
    INSERT INTO teams VALUES (10, 1, 100, 'Core'), (11, 1, 200, 'OtherTenant'), (12, 2, 100, 'Web');
    INSERT INTO members VALUES (100, 10, 'Alice'), (101, 10, 'Bob'), (102, 11, 'Eve'), (103, 12, 'Cara');
    INSERT INTO tags VALUES (1, 'rust'), (2, 'sql');
    INSERT INTO member_tags VALUES (100, 1), (100, 2), (101, 1);
    INSERT INTO memberships VALUES (100, 1, 'admin'), (100, 2, 'viewer'), (200, 1, 'owner');
  `);
});

after(async () => {
  await roPool?.close();
  await pool?.close();
  await database?.drop();
});

// [spec:pgorm:req:n-plus-one.batch-primitives.bindings/test]
test("findByIds, Linked.load, loadPaired and attach enforce scopes, short-circuit empties, and never mutate inputs", async () => {
  if (!roPool) throw new Error("pool not initialized");
  const TenantId = scope<"TenantId", number>("TenantId");

  const Org = model("orgs", {
    columns: { id: column("i32", { primaryKey: true }), name: column("text") },
  });
  const Team = model("teams", {
    columns: {
      id: column("i32", { primaryKey: true }),
      orgId: column("i32", { name: "org_id" }),
      tenantId: column("i32", { name: "tenant_id", scope: TenantId }),
      name: column("text"),
    },
  });
  const Member = model("members", {
    columns: {
      id: column("i32", { primaryKey: true }),
      teamId: column("i32", { name: "team_id" }),
      name: column("text"),
    },
  });
  const Tag = model("tags", {
    columns: { id: column("i32", { primaryKey: true }), label: column("text") },
  });
  const MemberTag = model("member_tags", {
    columns: {
      memberId: column("i32", { name: "member_id", primaryKey: true }),
      tagId: column("i32", { name: "tag_id", primaryKey: true }),
    },
  });
  const Membership = model("memberships", {
    columns: {
      tenantId: column("i32", { name: "tenant_id", primaryKey: true, scope: TenantId }),
      userId: column("i32", { name: "user_id", primaryKey: true }),
      role: column("text"),
    },
  });

  const orgTeams = Org.hasMany(Team, { from: "id", to: "orgId" });
  const teamMembers = Team.hasMany(Member, { from: "id", to: "teamId" });
  const memberTeam = Member.belongsTo(Team, { from: "teamId", to: "id" });
  const memberToMt = Member.hasMany(MemberTag, { from: "id", to: "memberId" });
  const mtToTag = MemberTag.belongsTo(Tag, { from: "tagId", to: "id" });
  const memberTags = Member.related(mtToTag, { via: memberToMt });
  const orgToMembers = Org.linked(orgTeams, teamMembers);

  const budget = QueryBudget.record({ maxQueries: 20, maxRepeatedFingerprint: 10 });
  await budget.scope(roPool, async (db) => {
    // 1. Unary PK findByIds: empty short-circuit (0 queries), filtered, aligned with duplicates & missing.
    assert.deepEqual(await Org.findByIds(db, []), []);
    assert.equal(budget.report().totalQueries, 0);

    const found = await Org.findByIds(db, [2, 1, 2, 99]);
    assert.deepEqual(new Set(found.map((r) => r.id)), new Set([1, 2]));
    assert.equal(budget.report().totalQueries, 1);

    const aligned = await Org.findByIds(db, [2, 99, 1, 2], { aligned: true });
    assert.deepEqual(aligned.map((r) => r?.name ?? null), ["Beta", null, "Acme", "Beta"]);

    // 2. Composite PK + Scoped model enforcement.
    const cx100 = TenantId(100);
    await assert.rejects(() => (Membership as any).findByIds(db, []), ConstructionError);
    assert.deepEqual(await Membership.findByIdsFor(cx100, db, []), []);

    const comp = await Membership.findByIdsFor(
      cx100,
      db,
      [[100, 2], { tenantId: 200, userId: 1 }, [100, 1]],
      { aligned: true },
    );
    assert.deepEqual(comp.map((r) => r?.role ?? null), ["viewer", null, "admin"]);

    // 3. Linked.load with scoped intermediate hop + empty short-circuit.
    const orgs = await Org.find().orderBy(Org.col("id").asc()).all(db);
    await assert.rejects(() => orgToMembers.load(db, orgs), ConstructionError);

    const beforeEmpty = budget.report().totalQueries;
    assert.deepEqual(await orgToMembers.load(db, [], { query: Member.findFor(cx100) }), []);
    assert.equal(budget.report().totalQueries, beforeEmpty);

    const beforeLinked = budget.report().totalQueries;
    const linkedMembers = await orgToMembers.load(db, orgs, {
      query: Member.findFor(cx100).orderBy(Member.col("id").asc()),
    });
    assert.equal(budget.report().totalQueries, beforeLinked + 1);
    assert.deepEqual(
      linkedMembers.map((bucket) => bucket.map((m) => m.name)),
      [["Alice", "Bob"], ["Cara"], []],
    );

    // 4. loadPaired and attach across Linked, Related, and Relation without mutating inputs.
    const pairedLinked = await orgToMembers.loadPaired(db, orgs, {
      query: Member.findFor(cx100).orderBy(Member.col("id").asc()),
    });
    assert.deepEqual(
      pairedLinked.map(([org, ms]) => [org.name, ms.map((m) => m.name)]),
      [["Acme", ["Alice", "Bob"]], ["Beta", ["Cara"]], ["Empty", []]],
    );

    const attachedOrgs = await orgToMembers.attach(db, orgs, "members", {
      query: Member.findFor(cx100).orderBy(Member.col("id").asc()),
    });
    assert.deepEqual(attachedOrgs.map((o) => o.members), linkedMembers);
    assert.ok(orgs.every((o) => !Object.hasOwn(o, "members")));

    const members = await Member.find().orderBy(Member.col("id").asc()).all(db);
    const attachedTags = await memberTags.attach(db, members, "tags", {
      query: Tag.find().orderBy(Tag.col("id").asc()),
    });
    assert.deepEqual(
      attachedTags.map((m) => m.tags.map((t) => t.label)),
      [["rust", "sql"], ["rust"], [], []],
    );
    assert.ok(members.every((m) => !Object.hasOwn(m, "tags")));

    const pairedToOne = await memberTeam.loadPaired(db, members.slice(0, 2), {
      query: Team.findFor(cx100),
    });
    assert.deepEqual(
      pairedToOne.map(([m, t]) => [m.name, t?.name ?? null]),
      [["Alice", "Core"], ["Bob", "Core"]],
    );
    const attachedTeam = await memberTeam.attach(db, members.slice(0, 2), "team", {
      query: Team.findFor(cx100),
    });
    assert.deepEqual(attachedTeam.map((m) => m.team?.name ?? null), ["Core", "Core"]);
    assert.ok(members.slice(0, 2).every((m) => !Object.hasOwn(m, "team")));

    // Invalid arguments fail before hitting the database.
    const beforeInvalid = budget.report().totalQueries;
    await assert.rejects(() => Org.findByIds(db, [1], { aligned: "yes" as never }), TypeError);
    await assert.rejects(() => orgToMembers.attach(db, orgs, ""), ConstructionError);
    await assert.rejects(() => orgToMembers.attach(db, orgs, 123 as never), TypeError);
    assert.equal(budget.report().totalQueries, beforeInvalid);
  });
});
