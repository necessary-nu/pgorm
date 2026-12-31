// Tests for limitPerParent and offsetPerParent on batched loaders in pgorm-napi.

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
  database = await scratchDatabase("pgorm_napi_per_parent");
  pool = new Pool(database.dsn, { maxSize: 2 });
  roPool = new ReadOnlyPool(database.dsn, { maxSize: 2 });
  await pool.batchExecute(`
    CREATE TABLE orgs (id INT PRIMARY KEY, name TEXT NOT NULL);
    CREATE TABLE teams (id INT PRIMARY KEY, org_id INT NOT NULL, tenant_id INT NOT NULL, name TEXT NOT NULL);
    CREATE TABLE posts (id INT PRIMARY KEY, org_id INT NOT NULL, team_id INT NOT NULL, score INT NOT NULL, title TEXT NOT NULL);
    CREATE TABLE tags (id INT PRIMARY KEY, name TEXT NOT NULL);
    CREATE TABLE org_tags (org_id INT NOT NULL, tag_id INT NOT NULL, PRIMARY KEY (org_id, tag_id));
    INSERT INTO orgs VALUES (1, 'Alpha'), (2, 'Beta'), (3, 'Empty');
    INSERT INTO teams VALUES (10, 1, 100, 'T1'), (11, 2, 100, 'T2'), (12, 1, 200, 'Other');
    INSERT INTO posts VALUES
      (1, 1, 10, 50, 'a1'), (2, 1, 10, 40, 'a2'), (3, 1, 10, 30, 'a3'), (4, 1, 12, 99, 'other'),
      (5, 2, 11, 20, 'b1'), (6, 2, 11, 10, 'b2');
    INSERT INTO tags VALUES (1, 't1'), (2, 't2'), (3, 't3');
    INSERT INTO org_tags VALUES (1, 1), (1, 2), (1, 3), (2, 2), (2, 3);
  `);
});

after(async () => {
  await roPool?.close();
  await pool?.close();
  await database?.drop();
});

// [spec:pgorm:req:n-plus-one.per-parent-limit.bindings/test]
test("limitPerParent and offsetPerParent slice Relation, Related and Linked loaders via LATERAL and validate bounds", async () => {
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
  const Post = model("posts", {
    columns: {
      id: column("i32", { primaryKey: true }),
      orgId: column("i32", { name: "org_id" }),
      teamId: column("i32", { name: "team_id" }),
      score: column("i32"),
      title: column("text"),
    },
  });
  const Tag = model("tags", {
    columns: { id: column("i32", { primaryKey: true }), name: column("text") },
  });
  const OrgTag = model("org_tags", {
    columns: {
      orgId: column("i32", { name: "org_id", primaryKey: true }),
      tagId: column("i32", { name: "tag_id", primaryKey: true }),
    },
  });

  const orgPosts = Org.hasMany(Post, { from: "id", to: "orgId" });
  const postOrg = Post.belongsTo(Org, { from: "orgId", to: "id" });
  const orgToOt = Org.hasMany(OrgTag, { from: "id", to: "orgId" });
  const otToTag = OrgTag.belongsTo(Tag, { from: "tagId", to: "id" });
  const orgTags = Org.related(otToTag, { via: orgToOt });
  const orgTeams = Org.hasMany(Team, { from: "id", to: "orgId" });
  const teamPosts = Team.hasMany(Post, { from: "id", to: "teamId" });
  const orgLinkedPosts = Org.linked(orgTeams, teamPosts);

  const budget = QueryBudget.record({ maxQueries: 20, maxRepeatedFingerprint: 10 });
  await budget.scope(roPool, async (db) => {
    const orgs = await Org.find().orderBy(Org.col("id").asc()).all(db);
    const dupedOrgs = [orgs[0]!, orgs[1]!, orgs[0]!, orgs[2]!];

    const top2 = await orgPosts.load(db, dupedOrgs, {
      query: Post.find().where(Post.col("score").lt(90)).orderBy(Post.col("score").desc()),
      limitPerParent: 2,
    });
    assert.deepEqual(
      top2.map((b) => b.map((r) => r.title)),
      [["a1", "a2"], ["b1", "b2"], ["a1", "a2"], []],
    );

    const sliced = await orgPosts.loadPaired(db, orgs, {
      query: Post.find().where(Post.col("score").lt(90)).orderBy(Post.col("score").desc()),
      limitPerParent: 1,
      offsetPerParent: 1,
    });
    assert.deepEqual(
      sliced.map(([o, ps]) => [o.name, ps.map((r) => r.title)]),
      [["Alpha", ["a2"]], ["Beta", ["b2"]], ["Empty", []]],
    );

    // limitPerParent: 0 short-circuits with zero queries.
    const beforeZero = budget.report().totalQueries;
    assert.deepEqual(await orgPosts.load(db, orgs, { limitPerParent: 0 }), [[], [], []]);
    assert.equal(budget.report().totalQueries, beforeZero);

    // Related.attach with limitPerParent + offsetPerParent.
    const tagged = await orgTags.attach(db, orgs, "topTags", {
      query: Tag.find().orderBy(Tag.col("id").desc()),
      limitPerParent: 1,
      offsetPerParent: 1,
    });
    assert.deepEqual(
      tagged.map((o) => o.topTags.map((t) => t.name)),
      [["t2"], ["t2"], []],
    );

    // Linked.load with scoped intermediate hop + limitPerParent.
    const cx100 = TenantId(100);
    const linkedTop = await orgLinkedPosts.load(db, orgs, {
      query: Post.findFor(cx100).orderBy(Post.col("score").desc()),
      limitPerParent: 1,
    });
    assert.deepEqual(
      linkedTop.map((b) => b.map((r) => r.title)),
      [["a1"], ["b1"], []],
    );

    // Validation refusals run zero queries.
    const beforeErr = budget.report().totalQueries;
    await assert.rejects(() => orgPosts.load(db, orgs, { limitPerParent: 1.5 }), TypeError);
    await assert.rejects(() => orgPosts.load(db, orgs, { offsetPerParent: "1" as never }), TypeError);
    await assert.rejects(() => orgPosts.load(db, orgs, { limitPerParent: -1 }), ConstructionError);
    await assert.rejects(
      () => orgPosts.load(db, orgs, { query: Post.find().limit(5), limitPerParent: 2 }),
      ConstructionError,
    );
    await assert.rejects(
      () => orgLinkedPosts.load(db, orgs, { query: Post.findFor(cx100).offset(1), offsetPerParent: 1 }),
      ConstructionError,
    );
    const posts = await Post.find().limit(1).all(db);
    const afterPost = budget.report().totalQueries;
    assert.equal(afterPost, beforeErr + 1);
    await assert.rejects(() => postOrg.load(db, posts, { limitPerParent: 1 }), ConstructionError);
    assert.equal(budget.report().totalQueries, afterPost);
  });
});
