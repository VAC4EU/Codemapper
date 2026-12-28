import type { Code as WireCode } from './generated/Code';
import type { CodeMeaning } from './generated/CodeMeaning';
import type { CustomMeaning } from './generated/CustomMeaning';
import type { MeaningState } from './generated/MeaningState';
import type { CodeTerm } from './generated/CodeTerm';
import type { CodeStatus } from './generated/CodeStatus';
import type { CodeVersions as WireCodeLinks } from './generated/CodeVersions';
import type { ConceptLink as WireConceptLink } from './generated/ConceptLink';
import type { ConceptLinks as WireConceptLinks } from './generated/ConceptLinks';
import type { TermType } from './generated/TermType';
import type { Concept as WireConcept } from './generated/Concept';
import type { ConceptsCodes as WireConceptsCodes } from './generated/ConceptsCodes';
import type { ImportedCode } from './generated/ImportedCode';
import type { DataMeta } from './generated/DataMeta';
import type { Mapping as WireMapping } from './generated/Mapping';
import type { MappingMeta } from './generated/MappingMeta';
import type { Vocabulary as WireVocabulary } from './generated/Vocabulary';
import type { VocabularyOrigin } from './generated/VocabularyOrigin';
import type { VocabularyVersionOrigin } from './generated/VocabularyVersionOrigin';

export type {
  CodeMeaning,
  CustomMeaning,
  MeaningState,
  CodeStatus,
  CodeTerm,
  TermType,
  DataMeta,
  MappingMeta,
  VocabularyVersionOrigin,
  VocabularyOrigin,
  WireCode,
  WireMapping,
  WireVocabulary,
};

export type JSONPrimitive = string | number | boolean | null;
export type JSONValue = JSONPrimitive | JSONObject | JSONArray;
export type JSONObject = { [key: string]: JSONValue };
export interface JSONArray extends Array<JSONValue> {}


export type VocabularyId = string;
export type VocabularyVersion = string;
export type ConceptId = string; // CUI
export type CodeId = string; // The actual code
export type Tag = string;

export type Vocabularies = { [key: VocabularyId]: Vocabulary };

export type Concepts = { [key: ConceptId]: Concept };

export type Codes = { [key: VocabularyId]: { [key: CodeId]: Code } };

export interface ConceptsCodes {
  concepts: Concepts;
  codes: Codes;
}

export interface Span {
  id: string;
  label: string;
  start: number;
  end: number;
}

export interface Indexing {
  text: string;
  spans: Span[];
  concepts: Concept[];
  selected: ConceptId[];
}

export const DEFAULT_INCLUDE_DESCENDANTS = false;

export const EMPTY_DATA_META: DataMeta = {
  allowedTags: [],
  ignoreTermTypes: [],
  ignoreSemanticTypes: [],
  includeDescendants: DEFAULT_INCLUDE_DESCENDANTS,
};

export function emptyMappingMeta(): MappingMeta {
  return {
    system: null,
    type: null,
    projects: [],
    definition: null,
  };
}

export interface MappingData {
  meta: DataMeta;
  vocabularies: Vocabularies;
  concepts: Concepts;
  codes: Codes;
  unassigned: CodeLinks;
}

function codeLinksFromWire(wire: WireCodeLinks): CodeLinks {
  let links: CodeLinks = {};
  for (let [vocId, codes] of Object.entries(wire)) {
    let map: VocCodeLinks = new Map();
    for (let [codeId, versions] of Object.entries(codes!)) {
      map.set(codeId, new Set(versions));
    }
    links[vocId] = map;
  }
  return links;
}

function codeLinksToWire(
  links: CodeLinks,
  vocabularies: Vocabularies,
): WireCodeLinks {
  let wire: WireCodeLinks = {};
  for (let [vocId, codes] of Object.entries(links)) {
    if (codes.size == 0) continue;
    let order = versionIds(vocabularies[vocId]);
    let wireCodes: { [key: CodeId]: VocabularyVersion[] } = {};
    for (let [codeId, versions] of codes) {
      if (versions.size > 0) wireCodes[codeId] = sortVersions(versions, order);
    }
    if (Object.keys(wireCodes).length > 0) wire[vocId] = wireCodes;
  }
  return wire;
}

function conceptLinksFromWire(wire: WireConceptLinks): {
  codes: CodeLinks;
  linkInfos: LinkInfos;
} {
  let codes: CodeLinks = {};
  let linkInfos: LinkInfos = {};
  for (let [vocId, vocCodes] of Object.entries(wire)) {
    for (let [codeId, groups] of Object.entries(vocCodes!)) {
      for (let group of groups!) {
        addVersions(codes, vocId, codeId, group.versions);
        for (let version of group.versions) {
          setLinkInfo(linkInfos, vocId, codeId, version, {
            term: group.term,
            termType: group.termType,
            retired: group.retired,
          });
        }
      }
    }
  }
  return { codes, linkInfos };
}

/** The groups of versions with the same link info, ordered like the vocabulary */
function conceptLinksToWire(concept: Concept, vocabularies: Vocabularies): WireConceptLinks {
  let wire: WireConceptLinks = {};
  for (let [vocId, codes] of Object.entries(concept.codes)) {
    let order = versionIds(vocabularies[vocId]);
    let wireCodes: { [key: CodeId]: WireConceptLink[] } = {};
    for (let [codeId, versions] of codes) {
      let groups: WireConceptLink[] = [];
      for (let version of sortVersions(versions, order)) {
        let info = getLinkInfo(concept.linkInfos, vocId, codeId, version) ?? UNKNOWN_LINK;
        let group = groups.find(
          (g) => g.term == info.term && g.termType == info.termType && g.retired == info.retired,
        );
        if (group === undefined) {
          groups.push({ versions: [version], ...info });
        } else {
          group.versions.push(version);
        }
      }
      if (groups.length > 0) wireCodes[codeId] = groups;
    }
    if (Object.keys(wireCodes).length > 0) wire[vocId] = wireCodes;
  }
  return wire;
}

function conceptFromWire(id: ConceptId, concept: WireConcept): Concept {
  return {
    id,
    name: concept.name,
    ...conceptLinksFromWire(concept.codes),
  };
}

function conceptsFromWire(wire: WireMapping['concepts']): Concepts {
  let concepts: Concepts = {};
  for (let [id, concept] of Object.entries(wire)) {
    concepts[id] = conceptFromWire(id, concept!);
  }
  return concepts;
}

/** The code with its versions on the server by meaning */
export function importedCode(id: CodeId, { code, serverMeanings }: ImportedCode): Code {
  return { id, ...code, serverMeanings };
}

export function conceptsCodesFromWire(wire: WireConceptsCodes): ConceptsCodes {
  let codes: Codes = {};
  for (let [vocId, vocCodes] of Object.entries(wire.codes)) {
    codes[vocId] = {};
    for (let [id, imported] of Object.entries(vocCodes!)) {
      codes[vocId][id] = importedCode(id, imported!);
    }
  }
  return { concepts: conceptsFromWire(wire.concepts), codes };
}

export function codesFromWire(wire: {
  [key in CodeId]?: WireCode;
}): { [key: CodeId]: Code } {
  let codes: { [key: CodeId]: Code } = {};
  for (let [id, code] of Object.entries(wire)) {
    codes[id] = { id, ...code! };
  }
  return codes;
}

export function vocabulariesFromWire(wire: {
  [key in VocabularyId]?: WireVocabulary;
}): Vocabularies {
  let vocabularies: Vocabularies = {};
  for (let [id, voc] of Object.entries(wire)) {
    vocabularies[id] = { id, ...voc! };
  }
  return vocabularies;
}

export function mappingFromWire(mapping: WireMapping): MappingData {
  let codes: Codes = {};
  for (let [vocId, vocCodes] of Object.entries(mapping.codes)) {
    codes[vocId] = codesFromWire(vocCodes!);
  }
  return {
    meta: mapping.meta,
    vocabularies: vocabulariesFromWire(mapping.vocabularies),
    concepts: conceptsFromWire(mapping.concepts),
    codes,
    unassigned: codeLinksFromWire(mapping.unassigned),
  };
}

export function mappingToWire(mapping: MappingData): WireMapping {
  let vocabularies: WireMapping['vocabularies'] = {};
  for (let { id, ...voc } of Object.values(mapping.vocabularies)) {
    vocabularies[id] = voc;
  }
  let codes: WireMapping['codes'] = {};
  for (let [vocId, vocCodes] of Object.entries(mapping.codes)) {
    let wire: { [key: CodeId]: WireCode } = {};
    for (let { id, serverMeanings, ...code } of Object.values(vocCodes)) {
      wire[id] = code;
    }
    if (Object.keys(wire).length > 0) codes[vocId] = wire;
  }
  let concepts: WireMapping['concepts'] = {};
  for (let concept of Object.values(mapping.concepts)) {
    concepts[concept.id] = {
      name: concept.name,
      codes: conceptLinksToWire(concept, mapping.vocabularies),
    };
  }
  return {
    formatVersion: '2',
    meta: mapping.meta,
    vocabularies,
    codes,
    concepts,
    unassigned: codeLinksToWire(mapping.unassigned, mapping.vocabularies),
  };
}

/** The versions of the code in the concept link or unassigned entry */
export function getVersions(
  links: CodeLinks,
  vocId: VocabularyId,
  codeId: CodeId,
): Set<VocabularyVersion> {
  return links[vocId]?.get(codeId) ?? new Set();
}

export function isUnassigned(
  unassigned: CodeLinks,
  vocId: VocabularyId,
  codeId: CodeId,
  version?: VocabularyVersion,
): boolean {
  let versions = unassigned[vocId]?.get(codeId);
  if (versions === undefined) return false;
  return version === undefined ? versions.size > 0 : versions.has(version);
}

export function addVersions(
  links: CodeLinks,
  vocId: VocabularyId,
  codeId: CodeId,
  versions: Iterable<VocabularyVersion>,
) {
  let codes = (links[vocId] ??= new Map());
  let set = codes.get(codeId);
  if (set === undefined) {
    set = new Set();
    codes.set(codeId, set);
  }
  for (let version of versions) set.add(version);
  if (set.size == 0) codes.delete(codeId);
}

/** Removes the versions, and the empty entry and map (A3, A5) */
export function removeVersions(
  links: CodeLinks,
  vocId: VocabularyId,
  codeId: CodeId,
  versions: Iterable<VocabularyVersion>,
) {
  let codes = links[vocId];
  let set = codes?.get(codeId);
  if (codes === undefined || set === undefined) return;
  for (let version of versions) set.delete(version);
  if (set.size == 0) codes.delete(codeId);
  if (codes.size == 0) delete links[vocId];
}

/** The codes of all concepts, with the versions of their links */
export function conceptsCodeIds(concepts: Concepts): CodeLinks {
  let links: CodeLinks = {};
  for (let concept of Object.values(concepts)) {
    for (let [vocId, codes] of Object.entries(concept.codes)) {
      for (let [codeId, versions] of codes) {
        addVersions(links, vocId, codeId, versions);
      }
    }
  }
  return links;
}

export function versionIds(voc: Vocabulary | undefined): VocabularyVersion[] {
  return voc?.versions.map((v) => v.version) ?? [];
}

/** Orders like `order`, latest first, without duplicates */
export function sortVersions(
  versions: Iterable<VocabularyVersion>,
  order: VocabularyVersion[],
): VocabularyVersion[] {
  let pos = (v: VocabularyVersion) => {
    let i = order.indexOf(v);
    return i == -1 ? order.length : i;
  };
  return Array.from(new Set(versions)).sort((a, b) => pos(a) - pos(b));
}

/** A regular meaning or the custom meaning of a code */
export type AnyMeaning = CodeMeaning | CustomMeaning;

export function isCustom(meaning: AnyMeaning): meaning is CustomMeaning {
  return !('terms' in meaning);
}

export function regularMeanings(code: Code): CodeMeaning[] {
  return code.meanings ?? [];
}

/** Without empty `meanings` */
function setMeanings(code: Code, meanings: CodeMeaning[]) {
  if (meanings.length == 0) delete code.meanings;
  else code.meanings = meanings;
}

/** The regular meanings and the custom meaning */
export function allMeanings(code: Code): AnyMeaning[] {
  let meanings = regularMeanings(code);
  return code.custom == null ? meanings : [...meanings, code.custom];
}

/** The code has no versions */
export function isEmptyCode(code: Code): boolean {
  return code.meanings == null && code.custom == null;
}

export function meaningVersions(meaning: AnyMeaning): VocabularyVersion[] {
  return isCustom(meaning) ? meaning.versions : meaning.terms.flatMap((t) => t.versions);
}

/** The custom term is active and has no term type */
export function meaningTerms(meaning: AnyMeaning): CodeTerm[] {
  if (!isCustom(meaning)) return meaning.terms;
  return [{ versions: meaning.versions, term: meaning.term, status: 'active', termType: null }];
}

/** The versions in which the code is in the mapping */
export function codeVersions(code: Code): VocabularyVersion[] {
  return allMeanings(code).flatMap(meaningVersions);
}

export function customVersions(code: Code): VocabularyVersion[] {
  return code.custom?.versions ?? [];
}

/** Merges the terms of a meaning that agree in all but their versions, and
 * orders the versions, terms and meanings like `order` (`Code::normalize`) */
export function normalizeCode(code: Code, order: VocabularyVersion[]) {
  let pos = (versions: VocabularyVersion[]) => order.indexOf(versions[0]);
  for (let meaning of regularMeanings(code)) {
    let terms: CodeTerm[] = [];
    for (let term of meaning.terms) {
      let t = terms.find(
        (t) => t.term == term.term && t.status == term.status && t.termType == term.termType,
      );
      if (t === undefined) {
        terms.push({ ...term, versions: [...term.versions] });
      } else {
        t.versions.push(...term.versions);
      }
    }
    for (let term of terms) {
      term.versions = sortVersions(term.versions, order);
    }
    meaning.terms = terms
      .filter((t) => t.versions.length > 0)
      .sort((a, b) => pos(a.versions) - pos(b.versions));
  }
  setMeanings(
    code,
    regularMeanings(code)
      .filter((m) => m.terms.length > 0)
      .sort((a, b) => pos(a.terms[0].versions) - pos(b.terms[0].versions)),
  );
  if (code.custom != null) {
    code.custom.versions = sortVersions(code.custom.versions, order);
    if (code.custom.versions.length == 0) delete code.custom;
  }
}

/** Applies `f` to the states of the meanings of the code in `versions` */
export function updateMeanings(
  code: Code,
  versions: Iterable<VocabularyVersion>,
  f: (state: MeaningState) => void,
) {
  let selected = new Set(versions);
  for (let meaning of allMeanings(code)) {
    if (meaningVersions(meaning).some((x) => selected.has(x))) f(meaning);
  }
}

/** Drops the code in `versions` */
export function removeCodeVersions(
  code: Code,
  versions: Iterable<VocabularyVersion>,
) {
  let removed = new Set(versions);
  setMeanings(
    code,
    regularMeanings(code)
      .map((m) => ({
        ...m,
        terms: m.terms
          .map((t) => ({ ...t, versions: t.versions.filter((x) => !removed.has(x)) }))
          .filter((t) => t.versions.length > 0),
      }))
      .filter((m) => m.terms.length > 0),
  );
  if (code.custom != null) {
    let versions = code.custom.versions.filter((x) => !removed.has(x));
    if (versions.length == 0) delete code.custom;
    else code.custom = { ...code.custom, versions };
  }
}

/** The versions of each regular meaning, as `Code.serverMeanings` for adding
 * the code back */
export function meaningGroups(code: Code): VocabularyVersion[][] {
  return regularMeanings(code).map(meaningVersions);
}

/** Adds the versions of `added` that `code` does not have, with the `enabled`
 * and `tag` of `code` where it has the meaning (`Code::add`,
 * `Code::add_custom`). The custom meaning joins the custom meaning, with the
 * term of the latest version, a regular one the meaning that has a version of
 * the same meaning by `added.serverMeanings`. */
export function mergeCode(code: Code, added: Code, order: VocabularyVersion[]) {
  let present = new Set(codeVersions(code));
  for (let meaning of regularMeanings(added)) {
    let versions = meaningVersions(meaning);
    let same = new Set(versions);
    for (let group of added.serverMeanings ?? []) {
      if (group.some((x) => same.has(x))) group.forEach((x) => same.add(x));
    }
    let terms = meaning.terms.map((t) => ({
      ...t,
      versions: t.versions.filter((x) => !present.has(x)),
    }));
    let m = code.meanings?.find((m) => meaningVersions(m).some((x) => same.has(x)));
    if (m === undefined) {
      (code.meanings ??= []).push({ ...meaning, terms });
    } else {
      m.terms.push(...terms);
    }
  }
  if (added.custom != null) {
    let versions = added.custom.versions.filter((x) => !present.has(x));
    if (code.custom == null) {
      code.custom = { ...added.custom, versions };
    } else {
      let pos = (vs: VocabularyVersion[]) => Math.min(...vs.map((x) => order.indexOf(x)));
      if (versions.length > 0 && pos(versions) < pos(code.custom.versions)) {
        code.custom.term = added.custom.term;
      }
      code.custom.versions.push(...versions);
    }
  }
  normalizeCode(code, order);
}

/** The code in the versions, with the values of the latest */
export interface CodeView {
  id: CodeId;
  versions: VocabularyVersion[];
  term: string;
  /** In one of the versions */
  custom: boolean;
  /** In one of the versions */
  enabled: boolean;
  tag: Tag | null;
  /** By version, as `versions` */
  status: {
    version: VocabularyVersion;
    term: string;
    status: CodeStatus;
    termType: TermType | null;
  }[];
  /** In the concept the view is for, by version */
  links: { version: VocabularyVersion; link: LinkInfo }[];
}

/** The versions of each vocabulary, latest first */
export type VocabularyOrders = { [key: VocabularyId]: VocabularyVersion[] };

export function vocabularyOrders(vocabularies: Vocabularies): VocabularyOrders {
  return Object.fromEntries(Object.entries(vocabularies).map(([id, voc]) => [id, versionIds(voc)]));
}

/** `order` are the versions of the vocabulary. `links` are the link infos of
 * the code in a concept, `null` from `?.` in a template, which the type
 * checker takes for `undefined` */
export function codeView(
  code: Code,
  order: VocabularyVersion[],
  versions?: Iterable<VocabularyVersion>,
  links?: Map<VocabularyVersion, LinkInfo> | null,
): CodeView {
  let selected = versions === undefined ? null : new Set(versions);
  let meanings = allMeanings(code);
  let terms = meanings
    .flatMap((meaning) =>
      meaningTerms(meaning).map((t) => ({
        meaning,
        term: t.term,
        status: t.status,
        termType: t.termType,
        versions: t.versions.filter((x) => selected == null || selected.has(x)),
      })),
    )
    .filter((t) => t.versions.length > 0);
  let sorted = sortVersions(terms.flatMap((t) => t.versions), order);
  let termAt = new Map(terms.flatMap((t) => t.versions.map((x) => [x, t] as const)));
  terms = Array.from(new Set(sorted.map((x) => termAt.get(x)!)));
  let latest = terms[0];
  let first = meanings[0];
  return {
    id: code.id,
    versions: sorted,
    term: latest?.term ?? (first === undefined ? '' : meaningTerms(first)[0].term),
    custom: terms.some((t) => isCustom(t.meaning)),
    enabled: terms.some((t) => t.meaning.enabled),
    tag: (latest?.meaning ?? first)?.tag ?? null,
    status: sorted.map((version) => {
      let t = termAt.get(version)!;
      return { version, term: t.term, status: t.status, termType: t.termType };
    }),
    links:
      links == null
        ? []
        : sorted.map((version) => ({ version, link: links.get(version) ?? UNKNOWN_LINK })),
  };
}

export function formatMultipleTags(tags: string[]): string {
  return 'multiple:' + tags.join('+');
}

/** E.g. `multiple:exclude+narrow` */
export function combineTags(tags: (Tag | null)[]): Tag | null {
  let parts = new Set<string>();
  for (let tag of tags) {
    if (tag == null) continue;
    for (let part of (tag.startsWith('multiple:') ? tag.slice('multiple:'.length) : tag).split('+')) {
      parts.add(part);
    }
  }
  let sorted = Array.from(parts).sort();
  if (sorted.length == 0) return null;
  if (sorted.length == 1) return sorted[0];
  return formatMultipleTags(sorted);
}

export function normalizeTag(tag: string | null, tags: string[]) {
  if (tag && !tags.includes(tag)) {
    let tag0 = tags.find((tag0) => tag0.toLowerCase() == tag!.toLowerCase());
    if (tag0 !== undefined) {
      console.log(`normalize tag ${tag} to ${tag0}`);
      return tag0;
    }
  }
  return tag;
}

export type Vocabulary = Readonly<WireVocabulary & { id: VocabularyId }>;

export interface Code extends WireCode {
  id: CodeId;
  /** Of a code to add: all its versions of the server, grouped by meaning */
  serverMeanings?: VocabularyVersion[][];
}

/** The version of a new custom vocabulary */
export const DEFAULT_CUSTOM_VERSION = '1';

export function compareVocabularies(v1: Vocabulary, v2: Vocabulary): number {
  return v1.id.localeCompare(v2.id);
}

/** The versions of codes of one vocabulary */
export type VocCodeLinks = Map<CodeId, Set<VocabularyVersion>>;

/** The versions in which codes are in a concept, or without concept */
export type CodeLinks = { [key: VocabularyId]: VocCodeLinks };

/** How a code is in a concept in a version */
export interface LinkInfo {
  /** The code's best term in the concept, or its preferred term if it is in the concept through a
   * target code, none if unknown */
  term: string | null;
  /** Of `term` */
  termType: TermType | null;
  /** The code is in the concept only through obsolete terms, of its target if it has one, but not
   * obsolete itself */
  retired: boolean;
}

export const UNKNOWN_LINK: LinkInfo = { term: null, termType: null, retired: false };

/** The link infos of the codes of a concept by version, absent if unknown */
export type LinkInfos = {
  [key: VocabularyId]: Map<CodeId, Map<VocabularyVersion, LinkInfo>>;
};

export function getLinkInfo(
  infos: LinkInfos,
  vocId: VocabularyId,
  codeId: CodeId,
  version: VocabularyVersion,
): LinkInfo | undefined {
  return infos[vocId]?.get(codeId)?.get(version);
}

export function setLinkInfo(
  infos: LinkInfos,
  vocId: VocabularyId,
  codeId: CodeId,
  version: VocabularyVersion,
  info: LinkInfo,
) {
  let codes = (infos[vocId] ??= new Map());
  let versions = codes.get(codeId);
  if (versions === undefined) {
    versions = new Map();
    codes.set(codeId, versions);
  }
  versions.set(version, info);
}

export interface Concept {
  readonly id: ConceptId;
  readonly name: string | null;
  codes: CodeLinks;
  /** Of the versions in `codes`; others are ignored */
  linkInfos: LinkInfos;
}

export function getCodesTag(concept: Concept, codes: Codes, orders: VocabularyOrders): Tag | null {
  let tag: Tag | null = null;
  let first = true;
  for (let vocId of Object.keys(concept.codes)) {
    for (let [codeId, versions] of concept.codes[vocId]) {
      let code = codes[vocId]?.[codeId];
      if (code === undefined) continue;
      let view = codeView(code, orders[vocId] ?? [], versions);
      if (!view.enabled) continue;
      if (first) {
        tag = view.tag;
        first = false;
      } else if (tag != view.tag) {
        return null;
      }
    }
  }
  return tag;
}

export function filterConcepts(
  concepts: Concepts,
  removeCuis: ConceptId[]
): Concepts {
  let res: Concepts = {};
  for (let cui in concepts) {
    if (!removeCuis.includes(cui)) {
      res[cui] = concepts[cui];
    }
  }
  return res;
}

export function tagsInCodes(codes: Code[]): Tag[] {
  let tags = new Set<Tag>();
  for (let code of codes) {
    for (let meaning of allMeanings(code)) {
      if (meaning.tag != null) tags.add(meaning.tag);
    }
  }
  return Array.from(tags);
}

/// Server version info
export interface ServerInfo {
  contactEmail: string;
  projectVersion: string;
  gitCommit: string;
  buildDate: string;
  url: string;
  defaultVocabularies: string[];
  defaultAllowedTags: string[];
  defaultIgnoreTermTypes: string[];
  defaultIgnoreSemanticTypes: string[];
}

export const EMPTY_SERVER_INFO: ServerInfo = {
  contactEmail: '',
  projectVersion: '',
  gitCommit: '',
  buildDate: '',
  url: '',
  defaultAllowedTags: [],
  defaultIgnoreTermTypes: [],
  defaultIgnoreSemanticTypes: [],
  defaultVocabularies: [],
};

export function cuiOfId(id: string): string {
  return 'C' + Array(8 - id.length).join('0') + id;
}
