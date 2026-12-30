// This file is part of CodeMapper.
//
// Copyright 2022-2024 VAC4EU - Vaccine monitoring Collaboration for Europe.
// Copyright 2017-2021 Erasmus Medical Center, Department of Medical Informatics.
//
// CodeMapper is free software: you can redistribute it and/or modify it under
// the terms of the GNU Affero General Public License as published by the Free
// Software Foundation, either version 3 of the License, or (at your option) any
// later version.
//
// This program is distributed in the hope that it will be useful, but WITHOUT
// ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS
// FOR A PARTICULAR PURPOSE. See the GNU Affero General Public License for more
// details.
//
// You should have received a copy of the GNU Affero General Public License
// along with this program. If not, see <http://www.gnu.org/licenses/>.

import {
  addVersions,
  allMeanings,
  Code,
  CodeId,
  CodeView,
  Codes,
  codeVersions,
  CodeLinks,
  ConceptId,
  Concepts,
  conceptsCodeIds,
  customVersions,
  DataMeta,
  formatMultipleTags,
  getVersions,
  MappingData,
  isCustom,
  isEmptyCode,
  isUnassigned,
  meaningTerms,
  meaningVersions,
  mergeCode,
  normalizeTag,
  removeCodeVersions,
  removeVersions,
  sortVersions,
  Tag,
  updateMeanings,
  versionIds,
  Vocabularies,
  VocabularyId,
  vocabularyOrders,
  VocabularyVersion,
} from './mapping-data';
import { Caches } from './caches';

/** A meaning of a code, with the term of its latest version and the concepts
 * of all its versions */
export interface CodeRow extends CodeView {
  code: Code;
  concepts: ConceptId[];
  /** Without concept in any of the versions */
  unassigned: boolean;
  /** Unique per row of a vocabulary */
  key: string;
}

export interface CodeState {
  enabled?: boolean;
  tag?: Tag | null;
}

export class Mapping {
  constructor(
    public meta: DataMeta,
    public vocabularies: Vocabularies,
    public concepts: Concepts,
    public codes: Codes,
    public unassigned: CodeLinks = {},
  ) {}

  static fromData(data: MappingData) {
    return new Mapping(
      data.meta,
      data.vocabularies,
      data.concepts,
      data.codes,
      data.unassigned,
    );
  }

  toData(): MappingData {
    return this;
  }

  deepClone(): Mapping {
    return Mapping.fromData(structuredClone(this.toData()));
  }

  public isEmpty() {
    return (
      Object.keys(this.concepts).length === 0 &&
      Object.values(this.unassigned).every((codes) => codes.size == 0)
    );
  }

  isUnassigned(
    vocId: VocabularyId,
    codeId: CodeId,
    version?: VocabularyVersion,
  ): boolean {
    return isUnassigned(this.unassigned, vocId, codeId, version);
  }

  numUnassigned(): number {
    return Object.values(this.unassigned).reduce((n, codes) => n + codes.size, 0);
  }

  numVocabularies(): number {
    return Object.keys(this.vocabularies).length;
  }

  /** The versions of the vocabulary, latest first */
  order(vocId: VocabularyId): VocabularyVersion[] {
    return versionIds(this.vocabularies[vocId]);
  }

  /** The concepts of the code, with the versions of their links */
  links(vocId: VocabularyId, codeId: CodeId): [ConceptId, Set<VocabularyVersion>][] {
    let links: [ConceptId, Set<VocabularyVersion>][] = [];
    for (let concept of Object.values(this.concepts)) {
      let versions = concept.codes[vocId]?.get(codeId);
      if (versions !== undefined && versions.size > 0) {
        links.push([concept.id, versions]);
      }
    }
    return links;
  }

  /** The `links` of all codes of the vocabulary */
  vocabularyLinks(vocId: VocabularyId): Map<CodeId, [ConceptId, Set<VocabularyVersion>][]> {
    let links = new Map<CodeId, [ConceptId, Set<VocabularyVersion>][]>();
    for (let concept of Object.values(this.concepts)) {
      for (let [codeId, versions] of concept.codes[vocId] ?? []) {
        if (versions.size == 0) continue;
        let codeLinks = links.get(codeId);
        if (codeLinks === undefined) {
          codeLinks = [];
          links.set(codeId, codeLinks);
        }
        codeLinks.push([concept.id, versions]);
      }
    }
    return links;
  }

  codesRows(vocId: VocabularyId, codes: Code[]): CodeRow[] {
    let links = this.vocabularyLinks(vocId);
    return codes.flatMap((code) => this.codeRows(vocId, code, undefined, links.get(code.id) ?? []));
  }

  /** The rows of a code, latest first, in the `versions` if given */
  codeRows(
    vocId: VocabularyId,
    code: Code,
    versions?: Set<VocabularyVersion>,
    links: [ConceptId, Set<VocabularyVersion>][] = this.links(vocId, code.id),
  ): CodeRow[] {
    let unassigned = getVersions(this.unassigned, vocId, code.id);
    let order = this.order(vocId);
    let rows: CodeRow[] = [];
    for (let meaning of allMeanings(code)) {
      let terms = meaningTerms(meaning)
        .map((t) => ({
          term: t.term,
          status: t.status,
          termType: t.termType,
          versions: t.versions.filter((v) => versions === undefined || versions.has(v)),
        }))
        .filter((t) => t.versions.length > 0);
      if (terms.length == 0) continue;
      let rowVersions = sortVersions(terms.flatMap((t) => t.versions), order);
      let latest = terms.find((t) => t.versions.includes(rowVersions[0]))!;
      let concepts = links
        .filter(([_, l]) => rowVersions.some((v) => l.has(v)))
        .map(([id]) => id);
      rows.push({
        code,
        id: code.id,
        versions: rowVersions,
        term: latest.term,
        custom: isCustom(meaning),
        enabled: meaning.enabled,
        tag: meaning.tag,
        status: terms.flatMap((t) =>
          t.versions.map((version) => ({
            version,
            term: t.term,
            status: t.status,
            termType: t.termType,
          })),
        ),
        links: [],
        concepts,
        unassigned: rowVersions.some((v) => unassigned.has(v)),
        key: `${code.id} ${rowVersions.join('+')}`,
      });
    }
    return rows.sort((a, b) => order.indexOf(a.versions[0]) - order.indexOf(b.versions[0]));
  }

  /** Sets `enabled` or `tag` of the code in the meanings of the versions */
  setCodeState(
    vocId: VocabularyId,
    codeId: CodeId,
    versions: Iterable<VocabularyVersion>,
    state: CodeState,
  ) {
    let code = this.codes[vocId]?.[codeId];
    if (code === undefined) return;
    updateMeanings(code, versions, (m) => {
      if (state.enabled !== undefined) m.enabled = state.enabled;
      if (state.tag !== undefined) m.tag = state.tag;
    });
  }

  /** Drops the versions of the codes that are neither in a concept nor
   * without concept, and the codes without versions */
  dropUnreferencedVersions(codes: { [key: VocabularyId]: Iterable<CodeId> }) {
    let assigned = conceptsCodeIds(this.concepts);
    for (let [vocId, codeIds] of Object.entries(codes)) {
      for (let codeId of codeIds) {
        let code = this.codes[vocId]?.[codeId];
        if (code === undefined) continue;
        let inConcept = getVersions(assigned, vocId, codeId);
        let unassigned = getVersions(this.unassigned, vocId, codeId);
        let unreferenced = codeVersions(code).filter(
          (x) => !inConcept.has(x) && !unassigned.has(x),
        );
        removeCodeVersions(code, unreferenced);
        if (isEmptyCode(code)) delete this.codes[vocId][codeId];
      }
    }
  }

  addMapping(data: MappingData) {
    let missing = Object.keys(data.vocabularies)
      .filter((vocId) => this.vocabularies[vocId] === undefined)
      .sort();
    if (missing.length) {
      throw new Error(
        `the vocabularies must already exist, but ${missing.join(', ')} ${missing.length == 1 ? 'does' : 'do'} not`,
      );
    }
    for (let [vocId, voc] of Object.entries(data.vocabularies)) {
      let voc1 = this.vocabularies[vocId];
      let versions1 = versionIds(voc1).join(', ');
      let versions = versionIds(voc).join(', ');
      if (versions1 != versions) {
        throw new Error(
          `the versions of vocabulary ${vocId} do not match: mapping has ${versions1}, added codes have ${versions}`,
        );
      }
    }
    // check that only custom codes are added to existing concepts
    for (let concept of Object.values(data.concepts)) {
      let concept0 = this.concepts[concept.id];
      if (concept0 === undefined) continue;
      for (let vocId of Object.keys(concept.codes)) {
        let codes0 = concept0.codes[vocId];
        if (codes0 === undefined) continue;
        for (let [codeId, versions] of concept.codes[vocId]) {
          let code = data.codes[vocId][codeId];
          let custom = new Set(customVersions(code));
          let linked = codes0.get(codeId) ?? new Set();
          for (let version of versions) {
            if (!linked.has(version) && !custom.has(version)) {
              throw new Error(
                `code ${vocId}/${codeId} is new in concept ${concept.id} in ${version} but not marked as custom`,
              );
            }
          }
        }
      }
    }

    for (let vocId of Object.keys(data.codes)) {
      let order = this.order(vocId);
      for (let [id, code] of Object.entries(data.codes[vocId])) {
        for (let meaning of allMeanings(code)) {
          meaning.tag = normalizeTag(meaning.tag, this.meta.allowedTags);
        }
        let code0 = (this.codes[vocId] ??= {})[id];
        if (code0 === undefined) {
          this.codes[vocId][id] = code;
          continue;
        }
        for (let meaning of allMeanings(code)) {
          if (!meaning.enabled) continue;
          updateMeanings(code0, meaningVersions(meaning), (m) => {
            m.enabled = true;
            if (meaning.tag && !m.tag) {
              m.tag = meaning.tag;
            } else if (meaning.tag && m.tag != meaning.tag) {
              m.tag = formatMultipleTags([m.tag!, meaning.tag]);
            }
          });
        }
        mergeCode(code0, code, order);
      }
    }

    for (let [cui, concept] of Object.entries(data.concepts)) {
      if (Object.keys(concept.codes).length == 0) continue;
      let concept0 = this.concepts[cui];
      if (concept0 === undefined) {
        this.concepts[cui] = concept;
      } else {
        for (let vocId of Object.keys(concept.codes)) {
          for (let [codeId, versions] of concept.codes[vocId]) {
            addVersions(concept0.codes, vocId, codeId, versions);
          }
        }
      }
    }

    for (let [vocId, codes] of Object.entries(data.unassigned)) {
      for (let [codeId, versions] of codes) {
        addVersions(this.unassigned, vocId, codeId, versions);
      }
    }
    this.dropAssignedFromUnassigned();
  }

  /** Remove the versions of codes from `unassigned` that are in a concept */
  dropAssignedFromUnassigned() {
    let assigned = conceptsCodeIds(this.concepts);
    for (let [vocId, codes] of Object.entries(this.unassigned)) {
      for (let codeId of Array.from(codes.keys())) {
        removeVersions(this.unassigned, vocId, codeId, getVersions(assigned, vocId, codeId));
      }
    }
  }

  availableTags(): Tag[] {
    return Array.from(new Set([...this.meta.allowedTags, ...this.allTags()]));
  }

  allTags(): Tag[] {
    let tags = new Set<Tag>();
    for (let codes of Object.values(this.codes)) {
      for (let code of Object.values(codes)) {
        for (let meaning of allMeanings(code)) {
          if (meaning.tag != null) tags.add(meaning.tag);
        }
      }
    }
    return Array.from(tags);
  }

  caches(): Caches {
    // reset: conceptsByCode lookup
    return Caches.create(this.concepts, this.codes, vocabularyOrders(this.vocabularies));
  }

  cleanupCheck(_caches: Caches) {
    for (const vocId of Object.keys(this.vocabularies)) {
      this.codes[vocId] ??= {};
    }
    let codes = Object.fromEntries(
      Object.entries(this.codes).map(([vocId, codes]) => [vocId, Object.keys(codes)]),
    );
    this.dropUnreferencedVersions(codes);
  }

  /** Adds the concepts, and the codes in the versions that are new. In the
   * other versions, a tag or enabled of the added codes is taken over. */
  addConceptsCodes(concepts: Concepts, codes: Codes) {
    for (let [id, concept] of Object.entries(concepts)) {
      this.concepts[id] = concept;
    }
    for (let vocId of Object.keys(codes)) {
      this.codes[vocId] ??= {};
      let order = this.order(vocId);
      for (let [id, code] of Object.entries(codes[vocId])) {
        let original = this.codes[vocId][id];
        if (original === undefined) {
          this.codes[vocId][id] = structuredClone(code);
        } else {
          for (let meaning of allMeanings(code)) {
            updateMeanings(original, meaningVersions(meaning), (m) => {
              if (meaning.tag) m.tag = meaning.tag;
              if (meaning.enabled) m.enabled = true;
            });
          }
          mergeCode(original, code, order);
        }
      }
    }
    this.dropAssignedFromUnassigned();
  }
}
