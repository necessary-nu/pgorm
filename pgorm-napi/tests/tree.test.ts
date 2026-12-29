// Tests for declarative ModelQuery.include (batched and lateral_json) in pgorm-napi.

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
  database = await scratchDatabase("pgorm_napi_tree");
  pool = new Pool(database.dsn, { maxSize: 2 });
  roPool = new ReadOnlyPool(database.dsn, { maxSize: 2 });
  await pool.batchExecute(`
    CREATE TABLE orgs (id INT PRIMARY KEY, name TEXT NOT NULL);
    CREATE TABLE profiles (id INT PRIMARY KEY, org_id INT NOT NULL, bio TEXT NOT NULL);
    CREATE TABLE teams (id INT PRIMARY KEY, org_id INT NOT NULL, tenant_id INT NOT NULL, name TEXT NOT NULL);
    CREATE TABLE members (id INT PRIMARY KEY, team_id INT NOT NULL, rank INT NOT NULL, name TEXT NOT NULL);
    CREATE TABLE tags (id INT PRIMARY KEY, label TEXT NOT NULL);
    CREATE TABLE org_tags (org_id INT NOT NULL, tag_id INT NOT NULL, PRIMARY KEY (org_id, tag_id));
    CREATE TABLE secrets (id INT PRIMARY KEY, org_id INT NOT NULL, raw BYTEA NOT NULL, token TEXT NOT NULL);
    INSERT INTO orgs VALUES (1, 'Acme'), (2, 'Beta'), (3, 'Gamma');
    INSERT INTO profiles VALUES (10, 1, 'Acme bio');
    INSERT INTO teams VALUES (100, 1, 7, 'Core'), (101, 1, 7, 'Infra'), (102, 1, 8, 'OtherTenant'), (103, 2, 7, 'Web');
    INSERT INTO members VALUES (1, 100, 3, 'Alice'), (2, 100, 2, 'Bob'), (3, 100, 1, 'Carl'), (4, 101, 5, 'Dana'), (5, 103, 9, 'Eve');
    INSERT INTO tags VALUES (1, 'rust'), (2, 'pg'), (3, 'orm');
    INSERT INTO org_tags VALUES (1, 1), (1, 2), (2, 3);
  `);
});

after(async () => {
  await roPool?.close();
  await pool?.close();
  await database?.drop();
});

// [spec:pgorm:req:n-plus-one.tree.bindings/test]
test("ModelQuery.include supports batched and single-query lateral_json trees with identical output and validation", async () => {
  if (!roPool) throw new Error("pool not initialized");
  const TenantId = scope<"TenantId", number>("TenantId");

  const Org = model("orgs", {
    columns: { id: column("i32", { primaryKey: true }), name: column("text") },
  });
  const Profile = model("profiles", {
    columns: {
      id: column("i32", { primaryKey: true }),
      orgId: column("i32", { name: "org_id" }),
      bio: column("text"),
    },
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
      rank: column("i32"),
      name: column("text"),
    },
  });
  const Tag = model("tags", {
    columns: { id: column("i32", { primaryKey: true }), label: column("text") },
  });
  const OrgTag = model("org_tags", {
    columns: {
      orgId: column("i32", { name: "org_id", primaryKey: true }),
      tagId: column("i32", { name: "tag_id", primaryKey: true }),
    },
  });
  const Secret = model("secrets", {
    columns: {
      id: column("i32", { primaryKey: true }),
      orgId: column("i32", { name: "org_id" }),
      raw: column("bytes"),
      token: column("text", { redacted: true }),
    },
  });

  const orgProfile = Org.hasOne(Profile, { from: "id", to: "orgId" });
  const orgTeams = Org.hasMany(Team, { from: "id", to: "orgId" });
  const teamMembers = Team.hasMany(Member, { from: "id", to: "teamId" });
  const orgToOt = Org.hasMany(OrgTag, { from: "id", to: "orgId" });
  const otToTag = OrgTag.belongsTo(Tag, { from: "tagId", to: "id" });
  const orgTags = Org.related(otToTag, { via: orgToOt });
  const orgLinkedMembers = Org.linked(orgTeams, teamMembers);
  const orgSecrets = Org.hasMany(Secret, { from: "id", to: "orgId" });

  const cx7 = TenantId(7);

  function buildTree(strategy: "batched" | "lateral_json") {
    return Org.findFor(cx7)
      .orderBy(Org.col("id").asc())
      .limit(2)
      .include(
        {
          profile: orgProfile,
          teams: {
            relation: orgTeams,
            orderBy: Team.col("id").asc(),
            include: {
              topMembers: {
                relation: teamMembers,
                orderBy: Member.col("rank").desc(),
                limitPerParent: 2,
              },
            },
          },
          tags: {
            related: orgTags,
            orderBy: Tag.col("id").asc(),
          },
          allMembers: {
            linked: orgLinkedMembers,
            orderBy: Member.col("id").asc(),
          },
        },
        { strategy },
      );
  }

  // 1. Default batched strategy executes <= 1 + E queries on ReadOnlyPool.
  const batchedBudget = QueryBudget.record({ maxQueries: 10, maxRepeatedFingerprint: 5 });
  const batched = await batchedBudget.scope(roPool, (db) => buildTree("batched").all(db));
  assert.ok(batchedBudget.report().totalQueries <= 6);
  assert.deepEqual(batched.map((o) => o.name), ["Acme", "Beta"]);
  assert.equal(batched[0]?.profile?.bio, "Acme bio");
  assert.equal(batched[1]?.profile, null);
  assert.deepEqual(batched[0]?.teams.map((t: any) => t.name), ["Core", "Infra"]);
  assert.deepEqual(batched[0]?.teams[0]?.topMembers.map((m: any) => m.name), ["Alice", "Bob"]);
  assert.deepEqual(batched[0]?.tags.map((t: any) => t.label), ["rust", "pg"]);
  assert.deepEqual(batched[1]?.allMembers.map((m: any) => m.name), ["Eve"]);

  // Empty root short-circuits child queries (only 1 root query runs).
  const emptyBudget = QueryBudget.record({ maxQueries: 5, maxRepeatedFingerprint: 5 });
  const emptyRes = await emptyBudget.scope(roPool, (db) =>
    Org.findFor(cx7).where(Org.col("id").eq(999)).include({ teams: orgTeams }).all(db),
  );
  assert.deepEqual(emptyRes, []);
  assert.equal(emptyBudget.report().totalQueries, 1);

  // 2. Opt-in lateral_json runs ONE single SQL query and matches batched output!
  const latBudget = QueryBudget.record({ maxQueries: 2, maxRepeatedFingerprint: 2 });
  const lateral = await latBudget.scope(roPool, (db) => buildTree("lateral_json").all(db));
  assert.equal(latBudget.report().totalQueries, 1);
  assert.deepEqual(lateral, batched);

  // 3. Construction-time refusals execute zero queries.
  assert.throws(() => Org.find().include({ teams: orgTeams }, { strategy: "join" as never }), ConstructionError);
  assert.throws(() => Org.find().include({ teams: orgTeams }, { strategy: 123 as never }), TypeError);
  assert.throws(() => Org.find().include({}), ConstructionError);
  assert.throws(() => Org.find().include({ name: orgProfile }), ConstructionError);
  assert.throws(() => Org.find().include({ members: teamMembers }), ConstructionError);
  assert.throws(() => Org.find().include({ teams: orgTeams }), ConstructionError);
  assert.throws(() => Org.find().include({ secrets: orgSecrets }, { strategy: "lateral_json" }), ConstructionError);
});
