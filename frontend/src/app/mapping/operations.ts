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
  MappingData,
  Code,
  CodeMeaning,
  CustomMeaning,
  Concept,
  ConceptsCodes,
  Concepts,
  Codes,
  ConceptId,
  Tag,
  Vocabulary,
  VocabularyId,
  VocabularyVersion,
  CodeId,
  JSONObject,
  addVersions,
  codeVersions,
  codeView,
  customVersions,
  isEmptyCode,
  meaningGroups,
  mergeCode,
  normalizeCode,
  removeCodeVersions,
  removeVersions,
  versionIds,
} from './mapping-data';
import { Mapping } from './mapping';
import { applyRemap, RemapResult } from './remap';
import { Messages } from './messages';
import { Caches } from './caches';
import { AllTopics } from './review';

export class OpError extends Error {}

const MAX_DESCRIBED_IDS = 10;

function summarizeIds(ids: string[]): string {
  if (ids.length <= MAX_DESCRIBED_IDS) return ids.join(', ');
  let rest = ids.length - MAX_DESCRIBED_IDS;
  return `${ids.slice(0, MAX_DESCRIBED_IDS).join(', ')} and ${rest} more`;
}

function expect(ok: boolean, message: string = '', ...rest: any) {
  if (!ok) {
    console.error('UNEXPECTED', message, ...rest);
    throw new OpError(message || 'unexpected');
  }
}

function arraySetEq<T>(a1: T[], a2: T[]): boolean {
  return setEq(new Set(a1), new Set(a2));
}

function setEq<T>(a1: Set<T>, a2: Set<T>): boolean {
  if (a1.size != a2.size) {
    return false;
  }
  for (const x1 of a1) {
    if (!a2.has(x1)) {
      return false;
    }
  }
  return true;
}

export interface Operand {
  mapping: Mapping;
  caches: Caches;
  allTopics: AllTopics;
  messages: Messages; // output
}

export abstract class Operation {
  // run the operation, return the inverse operation if anything was changed,
  // and it can be undone, and raise Error if the operation could not be applied
  public abstract run({
    mapping,
    caches,
    allTopics,
    messages,
  }: Operand): Operation;
  public abstract describe(): string;
  saveRequired: boolean;
  saveReviewRequired: boolean;
  noUndo: boolean;
  afterRunCallback: () => void = () => {};
  constructor(
    options: {
      noUndo?: boolean;
      saveRequired?: boolean;
      saveReviewRequired?: boolean;
    } = {},
  ) {
    this.noUndo = options.noUndo ?? false;
    this.saveRequired = options.saveRequired ?? false;
    this.saveReviewRequired = options.saveReviewRequired ?? false;
  }
  public withAfterRunCallback(callback: () => void) {
    this.afterRunCallback = callback;
    return this;
  }
  public static fromObject(obj: JSONObject): Operation {
    switch (obj['operation'] as string | undefined) {
      case 'setIncludeDescendants':
        let includeDescendants = obj['includeDescendants'];
        if (typeof includeDescendants == 'boolean') {
          return new SetIncludeDescendants(includeDescendants);
        }
        break;
    }
    throw new Error('Invalid operation: ' + obj['Operation']);
  }
  public toObject(): JSONObject {
    let obj = JSON.parse(JSON.stringify(this));
    obj['type'] = this.constructor.name;
    return obj;
  }
}

export class SetIncludeDescendants extends Operation {
  constructor(readonly includeDescendants: boolean) {
    super();
  }
  public override run({ mapping }: Operand): Operation {
    let includeDescendants = mapping.meta.includeDescendants;
    mapping.meta.includeDescendants = this.includeDescendants;
    return new SetIncludeDescendants(includeDescendants);
  }
  public override describe(): string {
    if (this.includeDescendants) {
      return 'Include descendant codes';
    } else {
      return 'Exclude descendant codes';
    }
  }
}

export type CodesByVoc = { [key: VocabularyId]: { [key: CodeId]: Code } };

/** Codes with versions, as arrays to be serializable */
export type CodeLinksArrays = {
  [key: VocabularyId]: [CodeId, VocabularyVersion[]][];
};

function countCodeIds(codeIds: CodeLinksArrays): number {
  return Object.values(codeIds).reduce((n, ids) => n + ids.length, 0);
}

/** Adds the codes in the versions the mapping does not have yet */
function addCodes(mapping: Mapping, codes: CodesByVoc) {
  for (const [vocId, codes1] of Object.entries(codes)) {
    let order = mapping.order(vocId);
    for (const [codeId, code] of Object.entries(codes1)) {
      let original = mapping.codes[vocId]?.[codeId];
      if (original === undefined) {
        let { serverMeanings, ...clone } = structuredClone(code);
        (mapping.codes[vocId] ??= {})[codeId] = clone;
      } else {
        mergeCode(original, code, order);
      }
    }
  }
}

function conceptsCodes(mapping: Mapping, concepts: Concept[]): CodesByVoc {
  let codes: CodesByVoc = {};
  for (const concept of concepts) {
    for (const [vocId, codeIds] of Object.entries(concept.codes)) {
      codes[vocId] ??= {};
      for (const codeId of codeIds.keys()) {
        let code = mapping.codes[vocId]?.[codeId];
        if (code !== undefined) {
          codes[vocId][codeId] = { ...structuredClone(code), serverMeanings: meaningGroups(code) };
        }
      }
    }
  }
  return codes;
}

export class AddConcept extends Operation {
  constructor(
    readonly concept: Concept,
    readonly codes: CodesByVoc,
  ) {
    super();
    expect(
      arraySetEq(Object.keys(this.codes), Object.keys(this.concept.codes)),
    );
    for (const [vocId, codes] of Object.entries(this.codes)) {
      expect(
        setEq(new Set(Object.keys(codes)), new Set(this.concept.codes[vocId].keys())),
      );
    }
  }

  override describe(): string {
    return `Add concept ${this.concept.id}`;
  }

  override run({ mapping }: Operand): Operation {
    let original = mapping.concepts[this.concept.id];
    if (original !== undefined) {
      throw new Error('Concept already added');
    }
    mapping.concepts[this.concept.id] = this.concept;
    addCodes(mapping, this.codes);
    mapping.dropAssignedFromUnassigned();
    return new RemoveConcept(this.concept.id);
  }
}

export class RemoveConcept extends Operation {
  constructor(readonly conceptId: ConceptId) {
    super();
  }

  override describe(): string {
    return `Remove concept ${this.conceptId}`;
  }

  override run({ mapping }: Operand): Operation {
    let concept = mapping.concepts[this.conceptId];
    expect(concept !== undefined);
    let codes = conceptsCodes(mapping, [concept]);
    delete mapping.concepts[this.conceptId];
    mapping.dropUnreferencedVersions(codeIdsOf(codes));
    return new AddConcept(concept, codes);
  }
}

function codeIdsOf(codes: CodesByVoc): { [key: VocabularyId]: CodeId[] } {
  return Object.fromEntries(
    Object.entries(codes).map(([vocId, codes]) => [vocId, Object.keys(codes)]),
  );
}

export class NoUndoInversion extends Operation {
  constructor(private description: string) {
    super({ noUndo: true });
  }
  public override run({}: Operand): Operation {
    throw new Error('Cannot invert non-undoable operation');
  }
  public override describe(): string {
    return this.description;
  }
}

export class AddConcepts extends Operation {
  constructor(
    readonly concepts: Concepts,
    readonly codes: Codes,
  ) {
    super();
  }

  override describe(): string {
    let ids = Object.keys(this.concepts);
    return `Add ${ids.length} concepts: ${summarizeIds(ids)}`;
  }
  override run({ mapping }: Operand): Operation {
    mapping.addConceptsCodes(this.concepts, this.codes);
    let ids = Object.keys(this.concepts).filter((id) => id in mapping.concepts);
    return new RemoveConcepts(ids);
  }
}

export class RemoveConcepts extends Operation {
  constructor(readonly ids: ConceptId[]) {
    super();
  }
  override describe(): string {
    return `Remove ${this.ids.length} concepts: ${summarizeIds(this.ids)}`;
  }
  override run({ mapping }: Operand): Operation {
    let concepts: Concepts = {};
    for (let id of this.ids) {
      let concept = mapping.concepts[id];
      expect(concept !== undefined);
      concepts[id] = concept;
    }
    let codes = conceptsCodes(mapping, Object.values(concepts));
    for (let id of this.ids) delete mapping.concepts[id];
    mapping.dropUnreferencedVersions(codeIdsOf(codes));
    return new AddConcepts(concepts, codes);
  }
}

/** Regular codes without concept, in their versions */
export class AddUnassignedCodes extends Operation {
  constructor(readonly codes: { [key: VocabularyId]: Code[] }) {
    super();
    for (let codes1 of Object.values(codes)) {
      for (let code of codes1) {
        expect(customVersions(code).length == 0, 'custom code', code);
      }
    }
  }

  override describe(): string {
    let ids = Object.entries(this.codes).flatMap(([vocId, codes]) =>
      codes.map((c) => `${vocId} ${c.id}`),
    );
    return `Add ${ids.length} codes without concept: ${summarizeIds(ids)}`;
  }

  override run({ mapping }: Operand): Operation {
    let added: CodeLinksArrays = {};
    for (let [vocId, codes] of Object.entries(this.codes)) {
      let voc = mapping.vocabularies[vocId];
      expect(voc !== undefined, 'unknown vocabulary', vocId);
      let order = versionIds(voc);
      for (let code of codes) {
        let versions = codeVersions(code).filter((x) => order.includes(x));
        let original = mapping.codes[vocId]?.[code.id];
        let present = original === undefined ? [] : codeVersions(original);
        expect(
          versions.every((x) => !present.includes(x)),
          'code already in the mapping',
          vocId,
          code.id,
        );
        let clone = structuredClone(code);
        removeCodeVersions(clone, codeVersions(code).filter((x) => !order.includes(x)));
        if (isEmptyCode(clone)) continue;
        if (original === undefined) {
          delete clone.serverMeanings;
          (mapping.codes[vocId] ??= {})[code.id] = clone;
        } else {
          mergeCode(original, clone, order);
        }
        addVersions(mapping.unassigned, vocId, code.id, versions);
        (added[vocId] ??= []).push([code.id, versions]);
      }
    }
    return new RemoveUnassignedCodes(added);
  }
}

/** Remove regular codes without concept, in the versions */
export class RemoveUnassignedCodes extends Operation {
  constructor(readonly codeIds: CodeLinksArrays) {
    super();
  }

  override describe(): string {
    return `Remove ${countCodeIds(this.codeIds)} codes without concept`;
  }

  override run({ mapping }: Operand): Operation {
    let removed: { [key: VocabularyId]: Code[] } = {};
    for (let [vocId, codeIds] of Object.entries(this.codeIds)) {
      for (let [codeId, versions] of codeIds) {
        let code = mapping.codes[vocId]?.[codeId];
        let custom = code === undefined ? [] : customVersions(code);
        expect(
          code !== undefined &&
            versions.every(
              (x) => !custom.includes(x) && mapping.isUnassigned(vocId, codeId, x),
            ),
          'not a regular code without concept',
          vocId,
          codeId,
        );
        let removedCode: Code = {
          id: codeId,
          meanings: structuredClone(code!.meanings),
          custom: structuredClone(code!.custom),
          serverMeanings: meaningGroups(code!),
        };
        removeCodeVersions(
          removedCode,
          codeVersions(code!).filter((x) => !versions.includes(x)),
        );
        removeVersions(mapping.unassigned, vocId, codeId, versions);
        removeCodeVersions(code!, versions);
        if (isEmptyCode(code!)) delete mapping.codes[vocId][codeId];
        (removed[vocId] ??= []).push(removedCode);
      }
    }
    return new AddUnassignedCodes(removed);
  }
}

export type CodeMeanings = {
  [key: VocabularyId]: {
    [key: CodeId]: { meanings?: CodeMeaning[]; custom?: CustomMeaning };
  };
};

function snapshotMeanings(
  mapping: Mapping,
  codes: { [key: VocabularyId]: Iterable<CodeId> },
): CodeMeanings {
  let meanings: CodeMeanings = {};
  for (let [vocId, codeIds] of Object.entries(codes)) {
    for (let codeId of codeIds) {
      let code = mapping.codes[vocId]?.[codeId];
      expect(code !== undefined, 'unknown code', { vocId, codeId });
      let { meanings: regular, custom } = structuredClone(code);
      (meanings[vocId] ??= {})[codeId] = {
        ...(regular && { meanings: regular }),
        ...(custom && { custom }),
      };
    }
  }
  return meanings;
}

/** Replaces the meanings of codes, the inverse of changes of `enabled` and `tag` */
export class SetCodeMeanings extends Operation {
  constructor(
    readonly meanings: CodeMeanings,
    readonly description: string,
  ) {
    super();
  }

  override describe(): string {
    return this.description;
  }

  override run({ mapping }: Operand): Operation {
    let codeIds = Object.fromEntries(
      Object.entries(this.meanings).map(([vocId, m]) => [vocId, Object.keys(m)]),
    );
    let original = snapshotMeanings(mapping, codeIds);
    for (let [vocId, codes] of Object.entries(this.meanings)) {
      for (let [codeId, meanings] of Object.entries(codes)) {
        let code = mapping.codes[vocId][codeId];
        if (meanings.meanings === undefined) delete code.meanings;
        else code.meanings = structuredClone(meanings.meanings);
        if (meanings.custom === undefined) delete code.custom;
        else code.custom = structuredClone(meanings.custom);
      }
    }
    return new SetCodeMeanings(original, this.description);
  }
}

export class SetCodesEnabled extends Operation {
  constructor(
    readonly vocId: VocabularyId,
    readonly codes: [CodeId, VocabularyVersion[]][],
    readonly enabled: boolean,
  ) {
    super();
  }

  override describe(): string {
    let what = this.enabled ? 'enabled' : 'disabled';
    let s = this.codes.length == 1 ? '' : 's';
    return `Set ${this.codes.length} code${s} ${what} in ${this.vocId}`;
  }

  override run({ mapping }: Operand): Operation {
    let original = snapshotMeanings(mapping, {
      [this.vocId]: this.codes.map(([codeId]) => codeId),
    });
    for (let [codeId, versions] of this.codes) {
      mapping.setCodeState(this.vocId, codeId, versions, { enabled: this.enabled });
    }
    return new SetCodeMeanings(original, this.describe());
  }
}

/** Put the versions of a code on the concepts, or without concept if there are
 * none */
function assignCode(
  mapping: Mapping,
  vocId: VocabularyId,
  codeId: CodeId,
  versions: VocabularyVersion[],
  conceptIds: ConceptId[],
) {
  if (conceptIds.length == 0) {
    addVersions(mapping.unassigned, vocId, codeId, versions);
  }
  for (let conceptId of conceptIds) {
    let concept = mapping.concepts[conceptId];
    expect(concept !== undefined, 'invalid CUI for custom code', conceptId);
    addVersions(concept.codes, vocId, codeId, versions);
  }
}

/** Removes the versions of a code from concepts and `unassigned` */
function unassignCode(
  mapping: Mapping,
  vocId: VocabularyId,
  codeId: CodeId,
  versions: VocabularyVersion[],
) {
  removeVersions(mapping.unassigned, vocId, codeId, versions);
  for (let concept of Object.values(mapping.concepts)) {
    removeVersions(concept.codes, vocId, codeId, versions);
  }
}

/** The concepts of the custom versions of a code (C6), none if it is without
 * concept in them */
export function customCodeConcepts(
  mapping: Mapping,
  vocId: VocabularyId,
  codeId: CodeId,
): ConceptId[] {
  let code = mapping.codes[vocId]?.[codeId];
  let custom = code === undefined ? [] : customVersions(code);
  if (custom.length == 0) return [];
  return mapping
    .links(vocId, codeId)
    .filter(([_, versions]) => versions.has(custom[0]))
    .map(([conceptId]) => conceptId);
}

/** A custom code in its custom versions, on the concepts or without concept */
export class AddCustomCode extends Operation {
  constructor(
    readonly vocId: VocabularyId,
    readonly code: Code,
    readonly conceptIds: ConceptId[],
  ) {
    super();
    expect(code.meanings == null && code.custom != null, 'not a custom code', code);
  }

  override describe(): string {
    let where = this.conceptIds.length ? this.conceptIds.join(', ') : 'without concept';
    let term = this.code.custom!.term;
    return `Add custom code ${where} ${this.vocId} ${term} ${this.code.id}`;
  }

  override run({ mapping }: Operand): Operation {
    let versions = codeVersions(this.code);
    let original = mapping.codes[this.vocId]?.[this.code.id];
    if (original === undefined) {
      (mapping.codes[this.vocId] ??= {})[this.code.id] = structuredClone(this.code);
    } else {
      let present = codeVersions(original);
      expect(versions.every((x) => !present.includes(x)), 'code already in the mapping');
      mergeCode(original, this.code, mapping.order(this.vocId));
    }
    assignCode(mapping, this.vocId, this.code.id, versions, this.conceptIds);
    return new RemoveCustomCode(this.vocId, this.code.id);
  }
}

/** Removes the custom versions of a code, its database versions stay */
export class RemoveCustomCode extends Operation {
  constructor(
    readonly vocId: VocabularyId,
    readonly codeId: CodeId,
  ) {
    super();
  }

  override describe(): string {
    return `Remove custom code ${this.vocId} ${this.codeId}`;
  }

  override run({ mapping }: Operand): Operation {
    let code = mapping.codes[this.vocId]?.[this.codeId];
    expect(code !== undefined);
    let custom = customVersions(code);
    expect(custom.length > 0, 'not a custom code');
    let conceptIds = customCodeConcepts(mapping, this.vocId, this.codeId);
    let removed: Code = {
      id: this.codeId,
      custom: structuredClone(code.custom),
    };
    unassignCode(mapping, this.vocId, this.codeId, custom);
    removeCodeVersions(code, custom);
    if (isEmptyCode(code)) delete mapping.codes[this.vocId][this.codeId];
    return new AddCustomCode(this.vocId, removed, conceptIds);
  }
}

/** Sets the term and the concepts of the custom versions of a code */
export class EditCustomCode extends Operation {
  constructor(
    readonly vocId: VocabularyId,
    readonly codeId: CodeId,
    readonly term: string,
    readonly conceptIds: ConceptId[],
  ) {
    super();
  }

  override describe(): string {
    return `Edit custom code ${this.vocId} ${this.codeId}`;
  }

  override run({ mapping }: Operand): Operation {
    let code = mapping.codes[this.vocId]?.[this.codeId];
    expect(code !== undefined);
    expect(code.custom != null, 'not a custom code');
    let meaning = code.custom!;
    let custom = meaning.versions;
    let term = meaning.term;
    let conceptIds = customCodeConcepts(mapping, this.vocId, this.codeId);
    meaning.term = this.term;
    unassignCode(mapping, this.vocId, this.codeId, custom);
    assignCode(mapping, this.vocId, this.codeId, custom, this.conceptIds);
    return new EditCustomCode(this.vocId, this.codeId, term, conceptIds);
  }
}

export interface VersionsTag {
  versions: VocabularyVersion[];
  tag: Tag | null;
}

export type CodeTags = { [key: VocabularyId]: { [key: CodeId]: VersionsTag } };

/** The tags of codes that differ */
export type TagConflicts = { [key: VocabularyId]: { [key: CodeId]: Tag | null } };

/** Tags the codes of the selected concepts in the versions of their links */
export function assignConceptsTags(
  selectedCuis: string[],
  mapping: Mapping,
  tag: Tag | null,
): { codeTags: CodeTags; conflicts: TagConflicts } {
  let codeTags: CodeTags = {};
  for (let cui of selectedCuis) {
    if (mapping.concepts[cui] === undefined) continue; // invalid selected CUI
    for (let [vocId, codeIds] of Object.entries(mapping.concepts[cui].codes)) {
      for (let [codeId, versions] of codeIds) {
        let entry = ((codeTags[vocId] ??= {})[codeId] ??= { versions: [], tag });
        for (let version of versions) {
          if (!entry.versions.includes(version)) entry.versions.push(version);
        }
      }
    }
  }
  let conflicts: TagConflicts = {};
  for (let cui of Object.keys(mapping.concepts)) {
    if (selectedCuis.includes(cui)) continue;
    for (let [vocId, codeIds] of Object.entries(mapping.concepts[cui].codes)) {
      for (let [codeId, versions] of codeIds) {
        let tagged = codeTags[vocId]?.[codeId];
        if (tagged === undefined) continue;
        if (!Array.from(versions).some((x) => tagged.versions.includes(x))) continue;
        let code = mapping.codes[vocId]?.[codeId];
        if (code === undefined) continue;
        let currentTag = codeView(code, mapping.order(vocId), versions).tag;
        if (currentTag == null || currentTag == tag) continue;
        (conflicts[vocId] ??= {})[codeId] = currentTag;
      }
    }
  }
  return { codeTags, conflicts };
}

export class CodesSetTag extends Operation {
  constructor(readonly codeTags: CodeTags) {
    super();
  }

  override describe(): string {
    let entries = Object.values(this.codeTags).flatMap((o) => Object.values(o));
    let tags = Array.from(new Set(entries.map((e) => e.tag)));
    let tag = tags.length == 1 ? tags[0] : undefined;
    let tagStr =
      tag == undefined ? 'various tags' : tag == null ? 'NO TAG' : tag;
    return `Codes set tags of ${entries.length} codes to ${tagStr}`;
  }

  override run({ mapping }: Operand): Operation {
    let codeIds = Object.fromEntries(
      Object.entries(this.codeTags).map(([vocId, o]) => [vocId, Object.keys(o)]),
    );
    let original = snapshotMeanings(mapping, codeIds);
    for (let [vocId, codes] of Object.entries(this.codeTags)) {
      for (let [codeId, { versions, tag }] of Object.entries(codes)) {
        mapping.setCodeState(vocId, codeId, versions, { tag });
      }
    }
    return new SetCodeMeanings(original, this.describe());
  }
}

export class EditVocabulary extends Operation {
  constructor(
    readonly oldId: VocabularyId,
    readonly newVoc: Vocabulary,
  ) {
    super({ saveReviewRequired: true });
  }

  override describe(): string {
    return `edit vocabulary ${this.oldId}`;
  }

  override run({ mapping, allTopics }: Operand): Operation {
    let oldVoc = mapping.vocabularies[this.oldId];
    if (oldVoc === undefined) throw new Error('invalid vocabulary identifier');
    let changeId = this.newVoc.id != this.oldId;
    if (changeId && mapping.vocabularies[this.newVoc.id])
      throw new Error('another vocabulary has this ID already');
    if (!oldVoc.custom) throw new Error('can only edit custom vocabularies');
    if (!this.newVoc.custom) throw new Error('vocabulary must stay custom');
    if (versionIds(oldVoc).join() != versionIds(this.newVoc).join())
      throw new Error('cannot change the versions of a vocabulary');
    let inv = new EditVocabulary(this.newVoc.id, oldVoc);
    mapping.vocabularies[this.newVoc.id] = this.newVoc;
    if (changeId) {
      delete mapping.vocabularies[this.oldId];
      mapping.codes[this.newVoc.id] = mapping.codes[this.oldId];
      delete mapping.codes[this.oldId];
      for (let concept of Object.values(mapping.concepts)) {
        let codes = concept.codes[this.oldId];
        if (codes !== undefined) {
          delete concept.codes[this.oldId];
          concept.codes[this.newVoc.id] = codes;
        }
      }
      let unassigned = mapping.unassigned[this.oldId];
      if (unassigned !== undefined) {
        delete mapping.unassigned[this.oldId];
        mapping.unassigned[this.newVoc.id] = unassigned;
      }
    }
    let topics = allTopics.byCode[this.oldId];
    if (topics) {
      delete allTopics.byCode[this.oldId];
      allTopics.byCode[this.newVoc.id] = topics;
    }
    return inv;
  }
}

export class AddVocabularies extends Operation {
  constructor(
    readonly vocs: Vocabulary[],
    readonly codes: { [key: VocabularyId]: Code[] },
    readonly conceptCodes: { [key: ConceptId]: CodeLinksArrays },
    readonly unassigned: CodeLinksArrays = {},
  ) {
    super();
  }

  override describe(): string {
    return `Add vocabularies ${this.vocs.map((v) => v.id)}`;
  }

  override run({ mapping }: Operand): Operation {
    for (let voc of this.vocs) {
      expect(
        mapping.vocabularies[voc.id] === undefined,
        'A vocabulary with that name already exists',
        voc.id,
      );
    }
    for (let voc of this.vocs) {
      mapping.vocabularies[voc.id] = voc;
    }
    for (let [vocId, codes] of Object.entries(this.codes)) {
      mapping.codes[vocId] = {};
      for (let code of codes) {
        mapping.codes[vocId][code.id] = code;
      }
    }
    for (let [cui, byVoc] of Object.entries(this.conceptCodes)) {
      for (let [vocId, codeIds] of Object.entries(byVoc)) {
        for (let [codeId, versions] of codeIds) {
          addVersions(mapping.concepts[cui].codes, vocId, codeId, versions);
        }
      }
    }
    for (let [vocId, codeIds] of Object.entries(this.unassigned)) {
      for (let [codeId, versions] of codeIds) {
        addVersions(mapping.unassigned, vocId, codeId, versions);
      }
    }
    return new DeleteVocabularies(this.vocs.map((v) => v.id));
  }
}

function codeLinksArrays(
  codes: Map<CodeId, Set<VocabularyVersion>>,
): [CodeId, VocabularyVersion[]][] {
  return Array.from(codes).map(([codeId, versions]) => [codeId, Array.from(versions)]);
}

export class DeleteVocabularies extends Operation {
  constructor(readonly vocIds: VocabularyId[]) {
    super();
  }

  override describe(): string {
    return `Remove vocabulary ${this.vocIds.join(', ')}`;
  }

  override run({ mapping }: Operand): Operation {
    let vocs: Vocabulary[] = this.vocIds.map((id) => mapping.vocabularies[id]);
    let codes: { [key: VocabularyId]: Code[] } = {};
    for (let vocId of this.vocIds) {
      codes[vocId] = Object.values(mapping.codes[vocId] ?? {});
      delete mapping.codes[vocId];
    }
    for (let vocId of this.vocIds) {
      delete mapping.vocabularies[vocId];
    }
    let conceptCodes: { [key: ConceptId]: CodeLinksArrays } = {};
    for (let concept of Object.values(mapping.concepts)) {
      for (let vocId of this.vocIds) {
        if (concept.codes[vocId]) {
          (conceptCodes[concept.id] ??= {})[vocId] = codeLinksArrays(
            concept.codes[vocId],
          );
          delete concept.codes[vocId];
        }
      }
    }
    let unassigned: CodeLinksArrays = {};
    for (let vocId of this.vocIds) {
      let codeIds = mapping.unassigned[vocId];
      if (codeIds === undefined) continue;
      unassigned[vocId] = codeLinksArrays(codeIds);
      delete mapping.unassigned[vocId];
    }
    return new AddVocabularies(vocs, codes, conceptCodes, unassigned);
  }
}

export class Remap extends Operation {
  constructor(private remap: RemapResult) {
    super({ saveRequired: true, noUndo: true });
  }
  override describe(): string {
    return 'Remap concept codes';
  }
  override run({ mapping, messages }: Operand): Operation {
    applyRemap(mapping, this.remap, messages);
    return new NoUndoInversion(this.describe());
  }
}

export class ImportMapping extends Operation {
  constructor(private mapping: MappingData) {
    super({ noUndo: true, saveRequired: true, saveReviewRequired: true });
  }
  override describe(): string {
    return 'Import initial mapping';
  }
  override run({ mapping, caches }: Operand): Operation {
    if (!mapping.isEmpty()) {
      throw new Error('Cannot import, the mapping is not empty');
    }
    mapping.vocabularies = this.mapping.vocabularies;
    mapping.concepts = this.mapping.concepts;
    mapping.codes = this.mapping.codes;
    mapping.unassigned = this.mapping.unassigned;
    mapping.meta = this.mapping.meta;
    return new NoUndoInversion(this.describe());
  }
}

export class AddMapping extends Operation {
  constructor(private mapping: MappingData) {
    super({ noUndo: true, saveRequired: true });
  }
  override describe(): string {
    return 'Import mapping';
  }
  override run({ mapping }: Operand): Operation {
    mapping.addMapping(this.mapping);
    return new NoUndoInversion(this.describe());
  }
}
