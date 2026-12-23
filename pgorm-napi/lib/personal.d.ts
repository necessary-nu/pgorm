/**
 * Personal and classified data declarations, first-party and host-language
 * regimes, inventories, exports, erasures, sweeps, offboarding, and reports.
 *
 * @module
 */

// [spec:pgorm:req:napi.personal-data]
// [spec:pgorm:req:napi.personal-data-terse]

import type { Entity } from "./entities.d.ts";
import type { JsonValue, OperationOptions, Param, Queryable, ReadOnlyQueryable } from "./index.d.ts";
import type { MigrationFile } from "./disjoint.d.ts";
import type { Column, ColumnKind, ColumnOptions, KindInput, Model } from "./models.d.ts";
import type { ScopeContext, ScopeOf } from "./scopes.d.ts";

// ---------------------------------------------------------------------------
// Closed choices (camelCase strings)
// ---------------------------------------------------------------------------

export type RecipientKind = "processor" | "controller" | "thirdParty";
export type GateKind = "optOut" | "optIn" | "none";
export type WhenRestrictedKind = "stop" | "continue";
export type FunctionSecurityKind = "definer" | "invoker";
export type SourceKind = "subject" | "derived" | { readonly thirdParty: string };
export type EraseChoice = "null" | "pseudonymise" | "deleteRow" | ReplaceValue;
export type PersonalRetainChoice = "untilErasure" | RetainFor;
export type ClassifiedRetainChoice = "untilDeleted" | RetainFor;

// GDPR / UK GDPR closed choices
export type GdprSafeguard =
  | "adequacy"
  | "bindingCorporateRules"
  | "standardClauses"
  | "codeOfConduct"
  | "certification"
  | "authorisedClauses"
  | "derogation";
export type UkGdprSafeguard =
  | "adequacy"
  | "bindingCorporateRules"
  | "idta"
  | "addendum"
  | "derogation";
export type GdprBasis =
  | "consent"
  | "contract"
  | "legalObligation"
  | "vitalInterests"
  | "publicTask"
  | "legitimateInterests";
export type UkGdprBasis = GdprBasis | "recognisedLegitimateInterest";
export type GdprSpecialCondition =
  | "explicitConsent"
  | "employment"
  | "vitalInterests"
  | "notForProfit"
  | "madePublic"
  | "legalClaims"
  | "substantialPublicInterest"
  | "healthOrSocialCare"
  | "publicHealth"
  | "archivingOrResearch";
export type GdprSpecialCategory =
  | "racialOrEthnicOrigin"
  | "politicalOpinions"
  | "religiousOrPhilosophicalBeliefs"
  | "tradeUnionMembership"
  | "genetic"
  | "biometric"
  | "health"
  | "sexLifeOrOrientation";
export type GdprRestrictedGround = "consent" | "legalClaims" | "othersRights" | "publicInterest";
export type GdprHoldGround =
  | "expression"
  | "legalObligation"
  | "publicHealth"
  | "archivingOrResearch"
  | "legalClaims";
export interface GdprAuthorisedByLaw {
  readonly authorisedByLaw: string;
}
export type GdprCriminalGround = "officialAuthority" | GdprAuthorisedByLaw;
export type GdprAutomatedGround = "contract" | "explicitConsent" | GdprAuthorisedByLaw;

// CCPA closed choices
export type CcpaRecipientKind = "serviceProvider" | "contractor" | "thirdParty";
export type CcpaBusinessPurpose =
  | "auditing"
  | "security"
  | "debugging"
  | "shortTermTransient"
  | "performingServices"
  | "advertisingAndMarketing"
  | "internalResearch"
  | "qualityAndSafety";
export type CcpaSensitiveUse = "permitted" | "notInferring" | "beyond";
export type CcpaSignificantDecisionKind =
  | "financialOrLending"
  | "housing"
  | "education"
  | "employment"
  | "healthcare"
  | "notSignificant";
export type CcpaCategoryKind =
  | "identifiers"
  | "customerRecords"
  | "protectedClassifications"
  | "commercial"
  | "biometric"
  | "internetActivity"
  | "geolocation"
  | "sensory"
  | "professional"
  | "education"
  | "inferences";
export type CcpaSensitiveKind =
  | "governmentIdentifier"
  | "accountCredentials"
  | "preciseGeolocation"
  | "racialOrEthnicOrigin"
  | "citizenshipOrImmigrationStatus"
  | "religiousOrPhilosophicalBeliefs"
  | "unionMembership"
  | "communicationContents"
  | "genetic"
  | "neural"
  | "biometric"
  | "health"
  | "sexLifeOrOrientation";
export type CcpaHoldException =
  | "transaction"
  | "security"
  | "debugging"
  | "freeSpeech"
  | "calEcpa"
  | "research"
  | "internalUses"
  | "legalObligation";

// APP closed choices
export type AppOverseasGround =
  | "reasonableSteps"
  | "similarLaw"
  | "consent"
  | "authorisedByLaw"
  | "permittedGeneralSituation"
  | "internationalAgreement"
  | "enforcement";
export type AppExpectedRelation = "related" | "directlyRelated";
export type AppPurpose =
  | "primary"
  | "consent"
  | "expected"
  | "authorisedByLaw"
  | "permittedGeneralSituation"
  | "permittedHealthSituation"
  | "enforcement"
  | { readonly expected: AppExpectedRelation };
export type AppSensitiveKind =
  | "racialOrEthnicOrigin"
  | "politicalOpinions"
  | "politicalAssociation"
  | "religiousBeliefs"
  | "philosophicalBeliefs"
  | "professionalOrTradeAssociation"
  | "tradeUnion"
  | "sexualOrientationOrPractices"
  | "criminalRecord"
  | "health"
  | "genetic"
  | "biometricForVerification"
  | "biometricTemplate";
export type AppSensitiveCollection = "consent" | { readonly exception: string };
export type AppCollectedFrom = "consent" | "authorisedByLaw" | "impracticable";
export type AppHoldReason = "requiredByLaw" | "commonwealthRecord";

// ---------------------------------------------------------------------------
// Opaque tagged regime facts
// ---------------------------------------------------------------------------

declare const factsTag: unique symbol;

export interface RegimeFactValue<R extends string, K extends string> {
  readonly [factsTag]: readonly [R, K];
}

export type JsonObject = { readonly [key: string]: JsonValue };

export interface BuiltInRegime<N extends string = string> {
  readonly name: N;
}

export interface HostRegimeDeclaration {
  readonly kind: "recipient" | "activity" | "category" | "hold";
  readonly name: string;
}

/** A regime written in JavaScript: `{ name, readFacts, check }`. */
export interface HostRegime<N extends string = string> {
  readonly name: N;
  readFacts(declaration: HostRegimeDeclaration, facts: JsonObject): JsonObject;
  check(report: InventoryReport): void | readonly string[];
}

export type Regime = BuiltInRegime | HostRegime;

// ---------------------------------------------------------------------------
// Declarations
// ---------------------------------------------------------------------------

export interface SubjectOptions<K extends ColumnKind = ColumnKind> {
  readonly key: K;
  readonly label?: string;
  readonly layer?: string;
}

export declare class Subject<N extends string = string, K extends ColumnKind = ColumnKind> {
  private constructor();
  readonly subjectName: N;
  readonly label: string;
  readonly layer: string;
  /** Declare a column of this subject's key kind holding this subject. */
  key<const O extends ColumnOptions = {}>(
    options?: O,
  ): Column<K, NoInfer<O> & { readonly subject: SubjectOf<N, K> }>;
}

export type SubjectOf<N extends string = string, K extends ColumnKind = ColumnKind> =
  & Subject<N, K>
  & ((id: KindInput<K>) => SubjectValue<N, K>);

export declare class SubjectValue<N extends string = string, K extends ColumnKind = any> {
  private constructor();
  readonly subject: SubjectOf<N, K>;
  readonly value: KindInput<K>;
}

export declare function subject<const N extends string, const K extends ColumnKind>(
  name: N,
  options: SubjectOptions<K>,
): SubjectOf<N, K>;

export declare class ClassificationLevel<S extends string = string, L extends string = string> {
  private constructor();
  readonly scheme: S;
  readonly name: L;
  readonly label: string;
  readonly rank: number;
}

export declare class Classification<S extends string = string> {
  private constructor();
  private readonly _scheme?: S;
}

export type ClassificationLevelInput = string | { readonly name: string; readonly label?: string };
type LevelNameOf<I> = I extends string ? I : I extends { readonly name: infer L extends string } ? L : never;

export type ClassificationOf<S extends string, L extends readonly ClassificationLevelInput[]> =
  & Classification<S>
  & { readonly [K in LevelNameOf<L[number]>]: ClassificationLevel<S, K> };

export declare function classification<const S extends string, const L extends readonly ClassificationLevelInput[]>(
  name: S,
  levels: L,
): ClassificationOf<S, L>;

export interface RecipientOptions {
  readonly kind: RecipientKind;
  readonly countries: readonly string[];
  readonly label?: string;
  readonly gdpr?: RegimeFactValue<"gdpr", "recipient">;
  readonly ukGdpr?: RegimeFactValue<"uk_gdpr" | "gdpr", "recipient">;
  readonly ccpa?: RegimeFactValue<"ccpa", "recipient">;
  readonly app?: RegimeFactValue<"app", "recipient">;
  readonly facts?: Readonly<Record<string, JsonObject>>;
}

export declare class Recipient<N extends string = string> {
  private constructor();
  readonly name: N;
  readonly label: string;
  readonly kind: RecipientKind;
  readonly countries: readonly string[];
}

export declare function recipient<const N extends string>(name: N, options: RecipientOptions): Recipient<N>;

export interface ActivityOptions {
  readonly purposes: readonly string[];
  readonly recipients?: readonly Recipient[];
  readonly gate: GateKind;
  readonly automatedDecisions?: readonly string[];
  readonly label?: string;
  readonly whenRestricted?: WhenRestrictedKind;
  readonly processor?: boolean;
  readonly gdpr?: RegimeFactValue<"gdpr", "activity">;
  readonly ukGdpr?: RegimeFactValue<"uk_gdpr" | "gdpr", "activity">;
  readonly ccpa?: RegimeFactValue<"ccpa", "activity">;
  readonly app?: RegimeFactValue<"app", "activity">;
  readonly facts?: Readonly<Record<string, JsonObject>>;
}

export declare class Activity<N extends string = string> {
  private constructor();
  readonly name: N;
  readonly label: string;
  readonly purposes: readonly string[];
  readonly recipients: readonly Recipient[];
  readonly gate: GateKind;
  readonly automatedDecisions: readonly string[];
  readonly whenRestricted: WhenRestrictedKind;
  readonly processor: boolean;
}

export declare function activity<const N extends string>(name: N, options: ActivityOptions): Activity<N>;

export interface HoldOptions {
  readonly label?: string;
  readonly gdpr?: RegimeFactValue<"gdpr", "hold">;
  readonly ukGdpr?: RegimeFactValue<"uk_gdpr" | "gdpr", "hold">;
  readonly ccpa?: RegimeFactValue<"ccpa", "hold">;
  readonly app?: RegimeFactValue<"app", "hold">;
  readonly facts?: Readonly<Record<string, JsonObject>>;
}

export declare class Hold<N extends string = string> {
  private constructor();
  readonly name: N;
  readonly label: string;
}

export declare function hold<const N extends string>(name: N, options?: HoldOptions): Hold<N>;

export interface RetainForOptions {
  readonly days?: number;
  readonly months?: number;
  readonly years?: number;
  readonly from?: string;
}

export declare class RetainFor {
  private constructor();
  readonly from: string | null;
}

export declare function retainFor(options: RetainForOptions): RetainFor;

export declare class ReplaceValue {
  private constructor();
  readonly value: unknown;
}

export declare function replace(value: Param): ReplaceValue;

declare const linkKind: unique symbol;
declare const linkFields: unique symbol;

export declare class SubjectLink<K extends string = string, F extends string = never> {
  private constructor();
  readonly [linkKind]?: K;
  readonly [linkFields]?: F;
}

export type ViaLink = SubjectLink<"via", never>;
export type AnyOfLink<F extends string = string> = SubjectLink<"any", F>;
export type AllOfLink<F extends string = string> = SubjectLink<"all", F>;
export type SubjectLinkInput<F extends string = string> = F | ViaLink | AnyOfLink<F> | AllOfLink<F>;

type ExtractLinkFields<L> =
  L extends string ? L
  : L extends SubjectLink<any, infer F> ? F
  : never;

export declare function anyOf<const L extends readonly (string | ViaLink | AnyOfLink<any> | AllOfLink<any>)[]>(
  ...links: L
): AnyOfLink<ExtractLinkFields<L[number]>>;

export declare function allOf<const F extends readonly string[]>(...columns: F): AllOfLink<F[number]>;
export declare function via(model: Model<any>): ViaLink;

declare const personalBrand: unique symbol;
declare const classifiedBrand: unique symbol;

export interface PersonalDataOptions {
  readonly activity: Activity | readonly Activity[];
  readonly retain: PersonalRetainChoice;
  readonly erase: EraseChoice;
  readonly level?: ClassificationLevel;
  readonly label?: string;
  readonly source?: SourceKind;
  readonly hold?: Hold;
  readonly anon?: string;
  readonly gdpr?: RegimeFactValue<"gdpr", "category">;
  readonly ukGdpr?: RegimeFactValue<"uk_gdpr" | "gdpr", "category">;
  readonly ccpa?: RegimeFactValue<"ccpa", "category">;
  readonly app?: RegimeFactValue<"app", "category">;
  readonly facts?: Readonly<Record<string, JsonObject>>;
}

export declare class PersonalCategory<N extends string = string> {
  private constructor();
  readonly [personalBrand]: true;
  readonly name: N;
  readonly label: string;
  readonly activities: readonly Activity[];
  readonly retain: PersonalRetainChoice;
  readonly erase: EraseChoice;
  readonly level: ClassificationLevel | null;
  readonly hold: Hold | null;
}

export type PersonalCategoryOf<N extends string = string> =
  & PersonalCategory<N>
  & {
    <const K extends ColumnKind, const O extends ColumnOptions = {}>(
      kind: K,
      options?: O,
    ): Column<K, NoInfer<O> & { readonly personal: PersonalCategory<N> }>;
    <K extends ColumnKind, O extends ColumnOptions, const Extra extends ColumnOptions = {}>(
      column: Column<K, O>,
      options?: Extra,
    ): Column<K, O & NoInfer<Extra> & { readonly personal: PersonalCategory<N> }>;
  };

export declare function personalData<const N extends string>(name: N, options: PersonalDataOptions): PersonalCategoryOf<N>;

export interface ClassifiedDataOptions {
  readonly retain: ClassifiedRetainChoice;
  readonly erase: EraseChoice;
  readonly level?: ClassificationLevel;
  readonly label?: string;
  readonly anon?: string;
}

export declare class ClassifiedCategory<N extends string = string> {
  private constructor();
  readonly [classifiedBrand]: true;
  readonly name: N;
  readonly label: string;
  readonly retain: ClassifiedRetainChoice;
  readonly erase: EraseChoice;
  readonly level: ClassificationLevel | null;
}

export type ClassifiedCategoryOf<N extends string = string> =
  & ClassifiedCategory<N>
  & {
    <const K extends ColumnKind, const O extends ColumnOptions = {}>(
      kind: K,
      options?: O,
    ): Column<K, NoInfer<O> & { readonly classified: ClassifiedCategory<N> }>;
    <K extends ColumnKind, O extends ColumnOptions, const Extra extends ColumnOptions = {}>(
      column: Column<K, O>,
      options?: Extra,
    ): Column<K, O & NoInfer<Extra> & { readonly classified: ClassifiedCategory<N> }>;
  };

export declare function classifiedData<const N extends string>(
  name: N,
  options: ClassifiedDataOptions,
): ClassifiedCategoryOf<N>;

export declare class PseudonymKey {
  private constructor();
  toString(): string;
  toJSON(): never;
}

export declare function pseudonymKey(bytes: Uint8Array): PseudonymKey;

export interface DisclosureOptions {
  readonly activity: Activity | string;
  readonly recipient: Recipient | string;
  readonly categories: readonly (PersonalCategory | string)[];
  readonly source?: string;
  readonly authority?: string;
}

export declare class Disclosure {
  private constructor();
  readonly activity: string;
  readonly recipient: string;
  readonly categories: readonly string[];
  readonly source: string | null;
  readonly authority: string | null;
}

export declare function disclosure(options: DisclosureOptions): Disclosure;

export interface CustomerOptions {
  readonly name: string;
  readonly contact: string;
  readonly context: string;
}

export declare class Customer {
  private constructor();
  readonly name: string;
  readonly contact: string;
  readonly context: string;
}

export declare function customer(options: CustomerOptions): Customer;

// ---------------------------------------------------------------------------
// Gaps, exports, erasure, choices, sweep, offboarding, and neutral reports
// ---------------------------------------------------------------------------

export type Gap =
  | { readonly kind: "unreviewed"; readonly message: string; readonly table: string; readonly subjects: readonly string[]; toString(): string }
  | { readonly kind: "untypedLink"; readonly message: string; readonly table: string; readonly relation: string; readonly column: string; readonly home: string; readonly subject: string; toString(): string }
  | { readonly kind: "unlevelled"; readonly message: string; readonly category: string; readonly scheme: string; toString(): string }
  | { readonly kind: "noLayer"; readonly message: string; readonly schema: string; readonly current: string; toString(): string }
  | { readonly kind: "layerDigest"; readonly message: string; readonly frozen: string; readonly current: string; toString(): string }
  | { readonly kind: "unlistedTable"; readonly message: string; readonly table: string; readonly constraint: string; readonly home: string; readonly subject: string; toString(): string }
  | { readonly kind: "missingColumn"; readonly message: string; readonly table: string; readonly column: string; readonly category: string; toString(): string }
  | { readonly kind: "columnType"; readonly message: string; readonly table: string; readonly column: string; readonly declared: string; readonly found: string; toString(): string }
  | { readonly kind: "undeclaredForeignKey"; readonly message: string; readonly table: string; readonly constraint: string; readonly references: string; readonly onDelete: string; toString(): string }
  | { readonly kind: "foreignKeyAction"; readonly message: string; readonly table: string; readonly constraint: string; readonly references: string; readonly declared: string; readonly found: string; toString(): string }
  | { readonly kind: "pgcrypto"; readonly message: string; readonly schema: string; readonly found: string | null; toString(): string }
  | { readonly kind: "pgauditMissing"; readonly message: string; readonly role: string; toString(): string }
  | { readonly kind: "pgauditRole"; readonly message: string; readonly role: string; readonly found: string | null; toString(): string }
  | { readonly kind: "accessRecordRoleMissing"; readonly message: string; readonly role: string; toString(): string }
  | { readonly kind: "accessRecordRoleCanLogin"; readonly message: string; readonly role: string; toString(): string }
  | { readonly kind: "pgauditLogParameter"; readonly message: string; toString(): string };

export interface Person {
  readonly name: string;
  readonly label: string;
  readonly id: JsonValue;
}

export type ChoiceKind = "opt_in" | "opt_out" | "restrict" | "unrestrict" | "erased";

export interface ChoiceRecord {
  readonly seq: number | bigint;
  readonly at: string;
  readonly activity: string | null;
  readonly kind: ChoiceKind;
  readonly statement: string | null;
  readonly by: string | null;
  readonly scopes: Readonly<Record<string, JsonValue>>;
}

export interface DisclosureRecord {
  readonly seq: number | bigint;
  readonly at: string;
  readonly recipient: string;
  readonly activity: string;
  readonly categories: readonly string[];
  readonly source: string | null;
  readonly authority: string | null;
  readonly scopes: Readonly<Record<string, JsonValue>>;
}

export interface Disclosed {
  readonly recipient: string;
  readonly times: readonly string[];
  readonly categories: readonly string[];
}

export interface ExportedRecipient {
  readonly name: string;
  readonly label: string;
  readonly kind: string;
  readonly countries: readonly string[];
  readonly facts: Readonly<Record<string, JsonValue>>;
}

export interface ExportedActivity {
  readonly name: string;
  readonly label: string;
  readonly purposes: readonly string[];
  readonly recipients: readonly string[];
  readonly gate: string;
  readonly automatedDecisions: readonly string[];
  readonly whenRestricted: string;
  readonly processor: boolean;
  readonly facts: Readonly<Record<string, JsonValue>>;
}

export interface ExportedHold {
  readonly name: string;
  readonly label: string;
  readonly facts: Readonly<Record<string, JsonValue>>;
}

export interface ExportedCategory {
  readonly name: string;
  readonly label: string;
  readonly personal: boolean;
  readonly activities: readonly string[];
  readonly retain: JsonValue;
  readonly erase: JsonValue;
  readonly hold: string | null;
  readonly level: string | null;
  readonly source: JsonValue;
  readonly facts: Readonly<Record<string, JsonValue>>;
}

export interface Recipients {
  readonly declared: readonly ExportedRecipient[];
  readonly disclosed: readonly Disclosed[];
}

export interface ExportedField {
  readonly field: string;
  readonly column: string;
  readonly label: string;
  readonly category: string;
  readonly value: JsonValue;
}

export interface ExportedRow {
  readonly key: Readonly<Record<string, JsonValue>>;
  readonly fields: readonly ExportedField[];
}

export interface ExportedTable {
  readonly schema: string;
  readonly table: string;
  readonly rows: readonly ExportedRow[];
}

export interface SubjectExport {
  readonly subject: Person;
  readonly digest: string;
  readonly categories: readonly ExportedCategory[];
  readonly activities: readonly ExportedActivity[];
  readonly recipients: readonly ExportedRecipient[];
  readonly holds: readonly ExportedHold[];
  readonly tables: readonly ExportedTable[];
  readonly choices: readonly ChoiceRecord[];
  readonly disclosures: readonly DisclosureRecord[];
}

export interface ErasedField {
  readonly field: string;
  readonly column: string;
  readonly category: string;
  readonly erasure: string;
  readonly rows: number;
}

export interface PseudonymisedField {
  readonly field: string;
  readonly column: string;
  readonly category: string;
  readonly rows: number;
}

export interface HeldField {
  readonly field: string;
  readonly column: string;
  readonly category: string;
  readonly hold: string;
  readonly rows: number;
  readonly until: string | null;
}

export interface SharedField {
  readonly field: string;
  readonly column: string;
  readonly category: string;
  readonly rows: number;
  readonly links: readonly string[];
}

export interface ErasedTable {
  readonly schema: string;
  readonly table: string;
  readonly deleted: number;
  readonly updated: number;
  readonly erased: readonly ErasedField[];
  readonly pseudonymised: readonly PseudonymisedField[];
  readonly held: readonly HeldField[];
  readonly shared: readonly SharedField[];
}

export interface OutsideTable {
  readonly schema: string;
  readonly table: string;
}

export interface KeptRecords {
  readonly hold: string;
  readonly choices: number;
  readonly disclosures: number;
  readonly until: string;
}

export interface ErasureReport {
  readonly subject: Person;
  readonly digest: string;
  readonly tables: readonly ErasedTable[];
  readonly outside: readonly OutsideTable[];
  readonly categories: readonly ExportedCategory[];
  readonly recipients: Recipients;
  readonly records: KeptRecords;
}

export interface ChoiceReport {
  readonly subject: Person;
  readonly digest: string;
  readonly entry: ChoiceRecord;
  readonly recipients: Recipients;
}

export interface SweptCategory {
  readonly category: string;
  readonly erasure: string;
  readonly rows: number;
}

export interface SweptTable {
  readonly schema: string;
  readonly table: string;
  readonly categories: readonly SweptCategory[];
}

export interface SweptRecords {
  readonly choices: number;
  readonly disclosures: number;
}

export interface SweepReport {
  readonly digest: string;
  readonly tables: readonly SweptTable[];
  readonly records: SweptRecords;
  readonly more: boolean;
}

export interface ScopeExportTable {
  readonly schema: string;
  readonly table: string;
  readonly rows: readonly Readonly<Record<string, JsonValue>>[];
}

export interface ScopeChoiceRecord extends ChoiceRecord {
  readonly subject: string;
  readonly id: JsonValue;
}

export interface ScopeDisclosureRecord extends DisclosureRecord {
  readonly subject: string;
  readonly id: JsonValue;
}

export interface ScopeExport {
  readonly digest: string;
  readonly scopes: Readonly<Record<string, JsonValue>>;
  readonly tables: readonly ScopeExportTable[];
  readonly choices: readonly ScopeChoiceRecord[];
  readonly disclosures: readonly ScopeDisclosureRecord[];
}

export interface DisposedTable {
  readonly schema: string;
  readonly table: string;
  readonly deleted: number;
  readonly updated: number;
  readonly erased: readonly ErasedField[];
  readonly pseudonymised: readonly PseudonymisedField[];
  readonly held: readonly HeldField[];
}

export interface DisposedRecords {
  readonly choices: number;
  readonly disclosures: number;
}

export interface DisposalReport {
  readonly digest: string;
  readonly scopes: Readonly<Record<string, JsonValue>>;
  readonly tables: readonly DisposedTable[];
  readonly outside: readonly OutsideTable[];
  readonly records: DisposedRecords;
}

export interface ProcessorActivity {
  readonly name: string;
  readonly label: string;
  readonly purposes: readonly string[];
  readonly categories: readonly ExportedCategory[];
  readonly recipients: readonly ExportedRecipient[];
  readonly automatedDecisions: readonly string[];
}

export interface CustomerSection {
  readonly customer: CustomerOptions;
  readonly activities: readonly ProcessorActivity[];
}

export interface ProcessorReport {
  readonly sections: readonly CustomerSection[];
  toString(): string;
}

export interface ReportLevel {
  readonly name: string;
  readonly label: string;
  readonly rank: number;
}

export interface ReportClassification {
  readonly name: string;
  readonly levels: readonly ReportLevel[];
}

export interface ReportTable {
  readonly schema: string;
  readonly table: string;
}

export interface ReportSubject {
  readonly name: string;
  readonly label: string;
  readonly homeTable: ReportTable | null;
}

export interface ReportActivity {
  readonly name: string;
  readonly label: string;
  readonly purposes: readonly string[];
  readonly recipients: readonly string[];
  readonly gate: string;
  readonly automatedDecisions: readonly string[];
  readonly whenRestricted: string;
  readonly processor: boolean;
  readonly subjects: readonly string[];
  readonly categories: readonly string[];
  readonly facts: Readonly<Record<string, JsonValue>>;
}

export type ReportRetention =
  | { readonly kind: "until_erasure" }
  | { readonly kind: "until_deleted" }
  | { readonly kind: "for"; readonly period: JsonValue; readonly from: string | null };

export interface ReportColumn {
  readonly schema: string;
  readonly table: string;
  readonly column: string;
  readonly field: string;
  readonly label: string;
}

export interface ReportGate {
  readonly activity: string;
  readonly gate: string;
  readonly derived: boolean;
}

export interface ReportCategory {
  readonly name: string;
  readonly label: string;
  readonly personal: boolean;
  readonly activities: readonly string[];
  readonly level: string | null;
  readonly source: string;
  readonly retain: ReportRetention;
  readonly erasure: string;
  readonly replacement: string | null;
  readonly hold: string | null;
  readonly columns: readonly ReportColumn[];
  readonly gates: readonly ReportGate[];
  readonly facts: Readonly<Record<string, JsonValue>>;
}

export interface ReportHold {
  readonly name: string;
  readonly label: string;
  readonly categories: readonly string[];
  readonly evidence: boolean;
  readonly facts: Readonly<Record<string, JsonValue>>;
}

export interface ReportEvidence {
  readonly retain: JsonValue;
  readonly hold: string;
  readonly holdLabel: string;
}

export interface ReportScopeColumn {
  readonly schema: string;
  readonly table: string;
  readonly column: string;
}

export interface ReportScope {
  readonly name: string;
  readonly parameter: string;
  readonly columns: readonly ReportScopeColumn[];
}

export interface InventoryReport {
  readonly classification: ReportClassification | null;
  readonly subjects: readonly ReportSubject[];
  readonly recipients: readonly ExportedRecipient[];
  readonly activities: readonly ReportActivity[];
  readonly categories: readonly ReportCategory[];
  readonly holds: readonly ReportHold[];
  readonly evidence: ReportEvidence;
  readonly functionSecurity: string;
  readonly scopes: readonly ReportScope[];
  readonly regimes: readonly string[];
  toString(): string;
}

// ---------------------------------------------------------------------------
// First-party regime reports
// ---------------------------------------------------------------------------

export interface GdprGround {
  readonly kind: string;
  readonly law?: string;
}

export interface GdprSubjectEntry {
  readonly name: string;
  readonly label: string;
}

export type GdprCategoryKind =
  | { readonly kind: "ordinary" }
  | { readonly kind: "special"; readonly category: string }
  | { readonly kind: "criminal" };

export interface GdprHoldRecord {
  readonly name: string;
  readonly label: string;
  readonly ground: string;
}

export interface GdprRetentionRecord {
  readonly limit: string;
  readonly erasure: string;
  readonly keptPseudonymised: boolean;
  readonly note?: string;
  readonly hold?: GdprHoldRecord;
}

export interface GdprColumnRecord {
  readonly schema: string;
  readonly table: string;
  readonly column: string;
  readonly field: string;
}

export interface GdprCategoryRecord {
  readonly name: string;
  readonly label: string;
  readonly kind: GdprCategoryKind;
  readonly source: string;
  readonly retention: GdprRetentionRecord;
  readonly columns: readonly GdprColumnRecord[];
}

export interface GdprTransferRecord {
  readonly country: string;
  readonly safeguard: string;
}

export interface GdprRecipientRecord {
  readonly name: string;
  readonly label: string;
  readonly kind: string;
  readonly countries: readonly string[];
  readonly transfers: readonly GdprTransferRecord[];
  readonly organisation?: string;
}

export interface GdprActivityRecord {
  readonly name: string;
  readonly label: string;
  readonly purposes: readonly string[];
  readonly basis: string;
  readonly special?: string;
  readonly criminal?: GdprGround;
  readonly automatedDecisions?: readonly string[];
  readonly automated?: GdprGround;
  readonly directMarketing: boolean;
  readonly subjects: readonly GdprSubjectEntry[];
  readonly categories: readonly GdprCategoryRecord[];
  readonly recipients: readonly GdprRecipientRecord[];
}

export interface GdprRegimeRecords {
  readonly regime: string;
  readonly activities: readonly GdprActivityRecord[];
}

export interface GdprRecords {
  readonly regimes: readonly GdprRegimeRecords[];
  toString(): string;
}

export interface GdprProcessorCategoryRecord {
  readonly name: string;
  readonly label: string;
  readonly kind: GdprCategoryKind;
  readonly source: string;
}

export interface GdprProcessorActivityRecord {
  readonly name: string;
  readonly label: string;
  readonly purposes: readonly string[];
  readonly categories: readonly GdprProcessorCategoryRecord[];
  readonly recipients: readonly GdprRecipientRecord[];
}

export interface GdprCustomerProcessorSection {
  readonly customer: CustomerOptions;
  readonly activities: readonly GdprProcessorActivityRecord[];
}

export interface GdprRegimeProcessorRecords {
  readonly regime: string;
  readonly sections: readonly GdprCustomerProcessorSection[];
}

export interface GdprProcessorRecords {
  readonly regimes: readonly GdprRegimeProcessorRecords[];
  toString(): string;
}

export interface CcpaDisclosedRecipient {
  readonly name: string;
  readonly label: string;
  readonly kind: string;
}

export type CcpaRetentionDisclosure =
  | { readonly kind: "period"; readonly period: string; readonly from?: string }
  | { readonly kind: "criteria"; readonly criteria: string };

export interface CcpaCategoryDisclosure {
  readonly name: string;
  readonly label: string;
  readonly category: string;
  readonly sensitive?: string;
  readonly sources: readonly string[];
  readonly businessPurposes: readonly string[];
  readonly commercialPurposes: readonly string[];
  readonly recipients: readonly CcpaDisclosedRecipient[];
  readonly sold: boolean;
  readonly soldTo: readonly CcpaDisclosedRecipient[];
  readonly shared: boolean;
  readonly sharedWith: readonly CcpaDisclosedRecipient[];
  readonly retention: CcpaRetentionDisclosure;
  readonly keptPseudonymised: boolean;
}

export interface CcpaSensitiveDisclosure {
  readonly kind: string;
  readonly categories: readonly string[];
  readonly businessPurposes: readonly string[];
  readonly commercialPurposes: readonly string[];
  readonly sensitiveUses: readonly string[];
}

export interface CcpaSignificantDecisionDisclosure {
  readonly decision: string;
  readonly kind: string;
  readonly activity: string;
  readonly activityLabel: string;
  readonly optOut: boolean;
  readonly appeal: boolean;
}

export interface CcpaDisclosures {
  readonly categories: readonly CcpaCategoryDisclosure[];
  readonly sensitive: readonly CcpaSensitiveDisclosure[];
  readonly significantDecisions: readonly CcpaSignificantDecisionDisclosure[];
  toString(): string;
}

export interface AppPolicyTable {
  readonly schema: string;
  readonly table: string;
}

export interface AppPolicyHold {
  readonly name: string;
  readonly label: string;
  readonly reason: string;
}

export interface AppPolicyCategory {
  readonly name: string;
  readonly label: string;
  readonly sensitive?: string;
  readonly sensitiveCollection?: JsonValue;
  readonly source: string;
  readonly collectedFrom?: string;
  readonly tables: readonly AppPolicyTable[];
  readonly activities: readonly string[];
  readonly purposes: readonly string[];
  readonly retention: ReportRetention;
  readonly erasure: string;
  readonly disposal: "destroyed_or_deidentified" | "kept_pseudonymised";
  readonly hold?: AppPolicyHold;
}

export interface AppPolicyActivity {
  readonly name: string;
  readonly label: string;
  readonly purposes: readonly string[];
  readonly app6Purpose: JsonValue;
  readonly directMarketing: boolean;
  readonly gate: string;
  readonly categories: readonly string[];
}

export interface AppPolicyOverseasRecipient {
  readonly name: string;
  readonly label: string;
  readonly kind: string;
  readonly overseas: Readonly<Record<string, string>>;
}

export interface AppOverseasDisclosure {
  readonly likely: boolean;
  readonly countries: readonly string[];
  readonly recipients: readonly AppPolicyOverseasRecipient[];
}

export interface AppPolicyChoiceActivity {
  readonly name: string;
  readonly label: string;
  readonly directMarketing: boolean;
  readonly purposes: readonly string[];
}

export interface AppPolicyChoices {
  readonly stoppedByOptOut: readonly AppPolicyChoiceActivity[];
  readonly startedByConsent: readonly AppPolicyChoiceActivity[];
}

export interface AppPolicyDecisionCategory {
  readonly name: string;
  readonly label: string;
  readonly sensitive?: string;
}

export interface AppPolicyAutomatedDecision {
  readonly decision: string;
  readonly activities: readonly string[];
  readonly categories: readonly AppPolicyDecisionCategory[];
}

export interface AppPolicyFacts {
  readonly categories: readonly AppPolicyCategory[];
  readonly purposes: readonly string[];
  readonly activities: readonly AppPolicyActivity[];
  readonly overseas: AppOverseasDisclosure;
  readonly choices: AppPolicyChoices;
  readonly automatedDecisions: readonly AppPolicyAutomatedDecision[];
  toString(): string;
}

// ---------------------------------------------------------------------------
// Inventory & personal namespace
// ---------------------------------------------------------------------------

export interface EvidenceOptions {
  readonly days?: number;
  readonly months?: number;
  readonly years?: number;
  readonly hold: Hold;
}

export type InventoryContextOption =
  | ScopeOf<string, any>
  | readonly ScopeOf<string, any>[]
  | Readonly<Record<string, ScopeOf<string, any>>>;

export interface InventoryOptions {
  readonly regimes?: readonly Regime[];
  readonly context?: InventoryContextOption;
  readonly functions: FunctionSecurityKind;
  readonly evidence: EvidenceOptions;
  readonly pgcryptoSchema?: string;
  readonly restrictable?: boolean;
  readonly accessRecord?: string;
}

export type InventoryTable = Model<any> | Entity<any>;

export declare namespace personal {
  export class KeyedInventory {
    private constructor();
    erase(db: Queryable, subject: SubjectValue, options?: OperationOptions): Promise<ErasureReport>;
    eraseFor(db: Queryable, cx: ScopeContext, subject: SubjectValue, options?: OperationOptions): Promise<ErasureReport>;
    sweep(db: Queryable, batch: number, options?: OperationOptions): Promise<SweepReport>;
    sweepFor(db: Queryable, cx: ScopeContext, batch: number, options?: OperationOptions): Promise<SweepReport>;
    disposeScope(db: Queryable, cx: ScopeContext, options?: OperationOptions): Promise<DisposalReport>;
  }

  export class ChoiceInventory {
    private constructor();
    optOut(db: Queryable, subject: SubjectValue, activity: Activity | string, options?: OperationOptions): Promise<ChoiceReport>;
    optOutFor(db: Queryable, cx: ScopeContext, subject: SubjectValue, activity: Activity | string, options?: OperationOptions): Promise<ChoiceReport>;
    optIn(db: Queryable, subject: SubjectValue, activity: Activity | string, options?: OperationOptions): Promise<ChoiceReport>;
    optInFor(db: Queryable, cx: ScopeContext, subject: SubjectValue, activity: Activity | string, options?: OperationOptions): Promise<ChoiceReport>;
    restrict(db: Queryable, subject: SubjectValue, options?: OperationOptions): Promise<ChoiceReport>;
    restrictFor(db: Queryable, cx: ScopeContext, subject: SubjectValue, options?: OperationOptions): Promise<ChoiceReport>;
    unrestrict(db: Queryable, subject: SubjectValue, options?: OperationOptions): Promise<ChoiceReport>;
    unrestrictFor(db: Queryable, cx: ScopeContext, subject: SubjectValue, options?: OperationOptions): Promise<ChoiceReport>;
  }

  export class Inventory {
    private constructor();
    readonly regimes: readonly string[];
    readonly digest: string;
    completeness(): readonly Gap[];
    verify(db: ReadOnlyQueryable, options?: OperationOptions): Promise<readonly Gap[]>;
    migrationFile(name: string): MigrationFile;
    anonymizerFile(name: string): MigrationFile;
    accessRecordFile(name: string): MigrationFile;
    checkFrozen(directory: string | URL): void;
    checkFrozenAnonymizer(directory: string | URL): void;
    checkFrozenAccessRecord(directory: string | URL): void;
    key(key: PseudonymKey): KeyedInventory;
    choice(statement?: string | null, by?: string | null): ChoiceInventory;
    export(db: ReadOnlyQueryable, subject: SubjectValue, options?: OperationOptions): Promise<SubjectExport>;
    exportFor(db: ReadOnlyQueryable, cx: ScopeContext, subject: SubjectValue, options?: OperationOptions): Promise<SubjectExport>;
    erase(db: Queryable, subject: SubjectValue, options?: OperationOptions): Promise<ErasureReport>;
    eraseFor(db: Queryable, cx: ScopeContext, subject: SubjectValue, options?: OperationOptions): Promise<ErasureReport>;
    sweep(db: Queryable, batch: number, options?: OperationOptions): Promise<SweepReport>;
    sweepFor(db: Queryable, cx: ScopeContext, batch: number, options?: OperationOptions): Promise<SweepReport>;
    optOut(db: Queryable, subject: SubjectValue, activity: Activity | string, options?: OperationOptions): Promise<ChoiceReport>;
    optOutFor(db: Queryable, cx: ScopeContext, subject: SubjectValue, activity: Activity | string, options?: OperationOptions): Promise<ChoiceReport>;
    optIn(db: Queryable, subject: SubjectValue, activity: Activity | string, options?: OperationOptions): Promise<ChoiceReport>;
    optInFor(db: Queryable, cx: ScopeContext, subject: SubjectValue, activity: Activity | string, options?: OperationOptions): Promise<ChoiceReport>;
    restrict(db: Queryable, subject: SubjectValue, options?: OperationOptions): Promise<ChoiceReport>;
    restrictFor(db: Queryable, cx: ScopeContext, subject: SubjectValue, options?: OperationOptions): Promise<ChoiceReport>;
    unrestrict(db: Queryable, subject: SubjectValue, options?: OperationOptions): Promise<ChoiceReport>;
    unrestrictFor(db: Queryable, cx: ScopeContext, subject: SubjectValue, options?: OperationOptions): Promise<ChoiceReport>;
    disclose(db: Queryable, subject: SubjectValue, disclosure: Disclosure, options?: OperationOptions): Promise<DisclosureRecord>;
    discloseFor(db: Queryable, cx: ScopeContext, subject: SubjectValue, disclosure: Disclosure, options?: OperationOptions): Promise<DisclosureRecord>;
    recipients(db: ReadOnlyQueryable, subject: SubjectValue, options?: OperationOptions): Promise<Recipients>;
    recipientsFor(db: ReadOnlyQueryable, cx: ScopeContext, subject: SubjectValue, options?: OperationOptions): Promise<Recipients>;
    exportScope(db: ReadOnlyQueryable, cx: ScopeContext, options?: OperationOptions): Promise<ScopeExport>;
    disposeScope(db: Queryable, cx: ScopeContext, options?: OperationOptions): Promise<DisposalReport>;
    processorReport(customers: readonly Customer[]): ProcessorReport;
    report(): InventoryReport;
  }

  export function inventory(tables: readonly InventoryTable[], options: InventoryOptions): Inventory;
}

export type KeyedInventory = personal.KeyedInventory;
export type ChoiceInventory = personal.ChoiceInventory;
export type Inventory = personal.Inventory;

// ---------------------------------------------------------------------------
// First-party regime namespaces (`gdpr`, `ukGdpr`, `ccpa`, `app`)
// ---------------------------------------------------------------------------

export interface GdprRecipientFactsOptions {
  readonly transfers?:
    | Readonly<Record<string, GdprSafeguard>>
    | readonly (readonly [string, GdprSafeguard] | { readonly country: string; readonly safeguard: GdprSafeguard })[];
  readonly organisation?: GdprSafeguard;
}

export interface UkGdprRecipientFactsOptions {
  readonly transfers?:
    | Readonly<Record<string, UkGdprSafeguard>>
    | readonly (readonly [string, UkGdprSafeguard] | { readonly country: string; readonly safeguard: UkGdprSafeguard })[];
  readonly organisation?: UkGdprSafeguard;
}

export interface GdprActivityFactsOptions {
  readonly basis?: GdprBasis;
  readonly special?: GdprSpecialCondition;
  readonly criminal?: GdprCriminalGround;
  readonly directMarketing?: boolean;
  readonly automated?: GdprAutomatedGround;
  readonly restricted?: GdprRestrictedGround;
}

export interface UkGdprActivityFactsOptions {
  readonly basis?: UkGdprBasis;
  readonly special?: GdprSpecialCondition;
  readonly criminal?: GdprCriminalGround;
  readonly directMarketing?: boolean;
  readonly automated?: GdprAutomatedGround;
  readonly restricted?: GdprRestrictedGround;
}

export interface GdprCategoryFactsOptions {
  readonly special?: GdprSpecialCategory;
  readonly criminal?: boolean;
}

export interface GdprHoldFactsOptions {
  readonly ground?: GdprHoldGround;
}

export declare const gdpr: {
  readonly regime: BuiltInRegime<"gdpr">;
  readonly ukRegime: BuiltInRegime<"uk_gdpr">;
  readonly authorisedByLaw: (law: string) => GdprAuthorisedByLaw;
  readonly recipient: (options?: GdprRecipientFactsOptions) => RegimeFactValue<"gdpr", "recipient">;
  readonly activity: (options?: GdprActivityFactsOptions) => RegimeFactValue<"gdpr", "activity">;
  readonly category: (options?: GdprCategoryFactsOptions) => RegimeFactValue<"gdpr", "category">;
  readonly hold: (options?: GdprHoldFactsOptions) => RegimeFactValue<"gdpr", "hold">;
  readonly records: (inventory: Inventory) => GdprRecords;
  readonly processorRecords: (inventory: Inventory, customers: readonly Customer[]) => GdprProcessorRecords;
  readonly portable: (subjectExport: SubjectExport) => SubjectExport;
};

export declare const ukGdpr: {
  readonly regime: BuiltInRegime<"uk_gdpr">;
  readonly authorisedByLaw: (law: string) => GdprAuthorisedByLaw;
  readonly recipient: (options?: UkGdprRecipientFactsOptions) => RegimeFactValue<"uk_gdpr", "recipient">;
  readonly activity: (options?: UkGdprActivityFactsOptions) => RegimeFactValue<"uk_gdpr", "activity">;
  readonly category: (options?: GdprCategoryFactsOptions) => RegimeFactValue<"uk_gdpr", "category">;
  readonly hold: (options?: GdprHoldFactsOptions) => RegimeFactValue<"uk_gdpr", "hold">;
};

export interface CcpaRecipientFactsOptions {
  readonly kind?: CcpaRecipientKind;
}

export interface CcpaActivityFactsOptions {
  readonly businessPurposes?: readonly CcpaBusinessPurpose[];
  readonly commercialPurposes?: readonly string[];
  readonly sold?: boolean;
  readonly shared?: boolean;
  readonly sensitiveUse?: CcpaSensitiveUse;
  readonly significantDecisions?:
    | Readonly<Record<string, CcpaSignificantDecisionKind>>
    | readonly (readonly [string, CcpaSignificantDecisionKind] | { readonly decision: string; readonly kind: CcpaSignificantDecisionKind })[];
  readonly appeal?: boolean;
}

export interface CcpaCategoryFactsOptions {
  readonly category?: CcpaCategoryKind;
  readonly sensitive?: CcpaSensitiveKind;
  readonly retentionCriteria?: string;
}

export interface CcpaHoldFactsOptions {
  readonly exception?: CcpaHoldException;
}

export declare const ccpa: {
  readonly regime: BuiltInRegime<"ccpa">;
  readonly recipient: (options?: CcpaRecipientFactsOptions) => RegimeFactValue<"ccpa", "recipient">;
  readonly activity: (options?: CcpaActivityFactsOptions) => RegimeFactValue<"ccpa", "activity">;
  readonly category: (options?: CcpaCategoryFactsOptions) => RegimeFactValue<"ccpa", "category">;
  readonly hold: (options?: CcpaHoldFactsOptions) => RegimeFactValue<"ccpa", "hold">;
  readonly disclosures: (inventory: Inventory) => CcpaDisclosures;
};

export interface AppRecipientFactsOptions {
  readonly overseas?:
    | Readonly<Record<string, AppOverseasGround>>
    | readonly (readonly [string, AppOverseasGround] | { readonly country: string; readonly ground: AppOverseasGround })[];
}

export interface AppActivityFactsOptions {
  readonly purpose?: AppPurpose;
  readonly expectedRelation?: AppExpectedRelation;
  readonly directMarketing?: boolean;
}

export interface AppCategoryFactsOptions {
  readonly sensitive?: AppSensitiveKind;
  readonly sensitiveCollection?: AppSensitiveCollection;
  readonly collectedFrom?: AppCollectedFrom;
}

export interface AppHoldFactsOptions {
  readonly reason?: AppHoldReason;
}

export declare const app: {
  readonly regime: BuiltInRegime<"app">;
  readonly recipient: (options?: AppRecipientFactsOptions) => RegimeFactValue<"app", "recipient">;
  readonly activity: (options?: AppActivityFactsOptions) => RegimeFactValue<"app", "activity">;
  readonly category: (options?: AppCategoryFactsOptions) => RegimeFactValue<"app", "category">;
  readonly hold: (options?: AppHoldFactsOptions) => RegimeFactValue<"app", "hold">;
  readonly policyFacts: (inventory: Inventory) => AppPolicyFacts;
};

export {};
