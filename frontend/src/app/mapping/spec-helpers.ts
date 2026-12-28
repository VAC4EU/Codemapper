import {
  Code,
  CodeMeaning,
  CustomMeaning,
  Concept,
  CodeLinks,
  EMPTY_DATA_META,
  normalizeCode,
  Tag,
  Vocabulary,
  VocabularyVersion,
  VocabularyVersionOrigin,
} from './mapping-data';
import { Mapping } from './mapping';

export function voc(
  id: string,
  versions: VocabularyVersion[],
  custom: boolean = false,
  revision: number = 1,
): Vocabulary {
  return {
    id,
    description: null,
    custom,
    versions: versions.map(
      (version): VocabularyVersionOrigin =>
        custom ? { version, origin: 'custom' } : { version, origin: 'non-umls', revision },
    ),
  };
}

/** The `meaning` option of the meanings, for `code` */
const meaningKeys = new WeakMap<CodeMeaning, number>();

/** The meanings with the `custom` option, for `code` */
const customMeanings = new WeakSet<CodeMeaning>();

export function meaning(
  versions: VocabularyVersion[],
  term: string,
  options: { custom?: boolean; enabled?: boolean; tag?: Tag | null; meaning?: number } = {},
): CodeMeaning {
  let m: CodeMeaning = {
    enabled: options.enabled ?? true,
    tag: options.tag ?? null,
    terms: [{ versions, term, status: 'active', termType: null }],
  };
  meaningKeys.set(m, options.meaning ?? 0);
  if (options.custom) customMeanings.add(m);
  return m;
}

/** The custom meaning of the versions */
export function customMeaning(
  versions: VocabularyVersion[],
  term: string,
  options: { enabled?: boolean; tag?: Tag | null } = {},
): CustomMeaning {
  return { enabled: options.enabled ?? true, tag: options.tag ?? null, term, versions };
}

/** A code with several meanings or terms is given once per term; the regular
 * meanings with the same `meaning` option are one, the custom ones are the
 * custom meaning with the first term */
export function code(id: string, ...meanings: CodeMeaning[]): Code {
  let groups = new Map<number, CodeMeaning>();
  let custom: CustomMeaning | undefined;
  for (let m of meanings) {
    if (customMeanings.has(m)) {
      let versions = m.terms.flatMap((t) => t.versions);
      if (custom === undefined) custom = customMeaning(versions, m.terms[0].term, m);
      else custom.versions.push(...versions);
      continue;
    }
    let key = meaningKeys.get(m) ?? 0;
    let group = groups.get(key);
    if (group === undefined) groups.set(key, structuredClone(m));
    else group.terms.push(...structuredClone(m.terms));
  }
  let regular = Array.from(groups.values());
  let code: Code = {
    id,
    ...(regular.length > 0 && { meanings: regular }),
    ...(custom && { custom }),
  };
  normalizeCode(code, []);
  return code;
}

/** Codes with versions by vocabulary */
export function codeLinks(codes: {
  [key: string]: [string, VocabularyVersion[]][];
}): CodeLinks {
  let res: CodeLinks = {};
  for (let [vocId, entries] of Object.entries(codes)) {
    res[vocId] = new Map(entries.map(([codeId, versions]) => [codeId, new Set(versions)]));
  }
  return res;
}

export function concept(
  id: string,
  codes: { [key: string]: [string, VocabularyVersion[]][] },
): Concept {
  return { id, name: `Concept ${id}`, codes: codeLinks(codes), linkInfos: {} };
}

export function mapping(
  vocs: Vocabulary[],
  concepts: Concept[],
  codes: { [key: string]: Code[] },
  unassigned: { [key: string]: [string, VocabularyVersion[]][] } = {},
): Mapping {
  return new Mapping(
    structuredClone(EMPTY_DATA_META),
    Object.fromEntries(vocs.map((v) => [v.id, v])),
    Object.fromEntries(concepts.map((c) => [c.id, c])),
    Object.fromEntries(
      Object.entries(codes).map(([vocId, codes]) => [
        vocId,
        Object.fromEntries(codes.map((c) => [c.id, c])),
      ]),
    ),
    codeLinks(unassigned),
  );
}

/** The links or unassigned entry of a vocabulary as plain arrays */
export function plain(
  codes: Map<string, Set<VocabularyVersion>> | undefined,
): { [key: string]: VocabularyVersion[] } {
  return Object.fromEntries(
    Array.from(codes ?? []).map(([codeId, versions]) => [codeId, Array.from(versions).sort()]),
  );
}
