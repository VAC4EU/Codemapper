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
  mappingFromWire,
  mappingToWire,
  normalizeCode,
  WireMapping,
} from './mapping-data';
import { Mapping } from './mapping';
import {
  applyRemap,
  fetchRemap,
  formatOrigin,
  formatVocabularyUpdate,
  RemapReport,
} from './remap';
import { ApiService } from './api.service';
import { Messages } from './messages';
import { code, concept, mapping, meaning, plain, voc } from './spec-helpers';

const ICD10 = 'ICD10';

describe('wire format', () => {
  it('round-trips with versions in the vocabulary order', () => {
    let wire: WireMapping = {
      formatVersion: '2',
      meta: { allowedTags: [], ignoreTermTypes: [], ignoreSemanticTypes: [], includeDescendants: false },
      vocabularies: {
        ICD10: {
          description: null,
          custom: false,
          versions: [
            { version: '2019', origin: 'non-umls', revision: 1 },
            { version: '1998', origin: 'umls', release: '2025AB' },
          ],
        },
      },
      codes: {
        ICD10: { 'A00.0': { meanings: [meaning(['2019', '1998'], 't')] } },
      },
      concepts: {
        C1: {
          name: 'one',
          codes: {
            ICD10: {
              'A00.0': [
                { versions: ['2019'], term: 'Cholera, classical', termType: 'synonym', retired: true },
              ],
            },
          },
        },
      },
      unassigned: { ICD10: { 'A00.0': ['1998'] } },
    };
    let data = mappingFromWire(structuredClone(wire));
    expect(data.concepts['C1'].codes[ICD10].get('A00.0')).toEqual(new Set(['2019']));
    data.unassigned[ICD10].set('A00.0', new Set(['1998']));
    let back = mappingToWire(data);
    expect(back.concepts['C1']).toEqual(wire.concepts['C1']);
    expect(back.unassigned).toEqual(wire.unassigned);
    expect(back.codes).toEqual(wire.codes);
    expect(back.vocabularies).toEqual(wire.vocabularies);
  });
});

describe('code meanings', () => {
  const order = ['2024', '2019', '1998'];

  it('normalize merges terms that differ only in their versions', () => {
    let c = code('A', meaning(['1998'], 't'), meaning(['2024'], 'u'), meaning(['2019'], 't'));
    normalizeCode(c, order);
    expect(c.meanings![0].terms).toEqual([
      { versions: ['2024'], term: 'u', status: 'active', termType: null },
      { versions: ['2019', '1998'], term: 't', status: 'active', termType: null },
    ]);
  });

  /** X1 of the plan: custom in 1998, in C1 in both versions and in C2 in 2019 */
  function x1(): Mapping {
    return mapping(
      [voc(ICD10, ['2019', '1998'])],
      [
        concept('C1', { ICD10: [['X1', ['2019', '1998']]] }),
        concept('C2', { ICD10: [['X1', ['2019']]] }),
        concept('C3', { ICD10: [['H54', ['1998']]] }),
        concept('C4', { ICD10: [['H54', ['2019']]] }),
      ],
      {
        ICD10: [
          code('X1', meaning(['2019'], 'db'), meaning(['1998'], 'custom', { custom: true })),
          code(
            'H54',
            meaning(['2019'], 'blindness', { meaning: 1 }),
            meaning(['1998'], 'blindness'),
          ),
        ],
      },
    );
  }

  it('sets the state in the meanings of the versions', () => {
    let m = x1();
    m.setCodeState(ICD10, 'H54', ['2019'], { tag: 'narrow' });
    expect(m.codes[ICD10]['H54'].meanings).toEqual([
      meaning(['2019'], 'blindness', { tag: 'narrow', meaning: 1 }),
      meaning(['1998'], 'blindness'),
    ]);
    m.setCodeState(ICD10, 'X1', ['1998'], { enabled: false });
    expect(m.codes[ICD10]['X1'].meanings!.map((w) => w.enabled)).toEqual([true]);
    expect(m.codes[ICD10]['X1'].custom?.enabled).toBe(false);
  });

  it('has a row per meaning', () => {
    let m = x1();
    let rows = m.codeRows(ICD10, m.codes[ICD10]['X1']);
    expect(rows.map((r) => [r.versions, r.term, r.custom, r.concepts])).toEqual([
      [['2019'], 'db', false, ['C1', 'C2']],
      [['1998'], 'custom', true, ['C1']],
    ]);
    rows = m.codeRows(ICD10, m.codes[ICD10]['H54']);
    expect(rows.map((r) => [r.versions, r.term, r.concepts])).toEqual([
      [['2019'], 'blindness', ['C4']],
      [['1998'], 'blindness', ['C3']],
    ]);
  });

  it('shows the latest term and the concepts of all versions of a meaning', () => {
    let m = mapping(
      [voc(ICD10, ['2019', '1998'])],
      [
        concept('C1', { ICD10: [['A', ['2019']]] }),
        concept('C2', { ICD10: [['A', ['1998']]] }),
      ],
      { ICD10: [code('A', meaning(['1998'], 'old'), meaning(['2019'], 'new'))] },
    );
    let rows = m.codeRows(ICD10, m.codes[ICD10]['A']);
    expect(rows.map((r) => [r.versions, r.term, r.concepts])).toEqual([
      [['2019', '1998'], 'new', ['C1', 'C2']],
    ]);
    rows = m.codeRows(ICD10, m.codes[ICD10]['A'], new Set(['1998']));
    expect(rows.map((r) => [r.versions, r.term, r.concepts])).toEqual([
      [['1998'], 'old', ['C2']],
    ]);
  });

  it('marks a meaning without concept in some of its versions', () => {
    let m = mapping(
      [voc(ICD10, ['2019', '1998'])],
      [concept('C1', { ICD10: [['A', ['2019']]] })],
      { ICD10: [code('A', meaning(['2019', '1998'], 'a'))] },
    );
    m.unassigned[ICD10] = new Map([['A', new Set(['1998'])]]);
    let rows = m.codeRows(ICD10, m.codes[ICD10]['A']);
    expect(rows.map((r) => [r.concepts, r.unassigned])).toEqual([[['C1'], true]]);
    rows = m.codeRows(ICD10, m.codes[ICD10]['A'], new Set(['2019']));
    expect(rows.map((r) => [r.concepts, r.unassigned])).toEqual([[['C1'], false]]);
  });
});

describe('adding mappings', () => {
  function target(): Mapping {
    return mapping(
      [voc(ICD10, ['2019', '1998'])],
      [concept('C1', { ICD10: [['A', ['2019', '1998']]] })],
      { ICD10: [code('A', meaning(['2019', '1998'], 'a'))] },
    );
  }

  it('merges codes and links', () => {
    let m = target();
    let added = mapping(
      [voc(ICD10, ['2019', '1998'])],
      [concept('C1', { ICD10: [['A', ['2019', '1998']]] }), concept('C2', { ICD10: [['B', ['2019']]] })],
      {
        ICD10: [
          code('A', meaning(['2019', '1998'], 'a', { tag: 'narrow' })),
          code('B', meaning(['2019'], 'b')),
        ],
      },
    );
    m.addMapping(added);
    expect(m.codes[ICD10]['A'].meanings).toEqual([meaning(['2019', '1998'], 'a', { tag: 'narrow' })]);
    expect(plain(m.concepts['C2'].codes[ICD10])).toEqual({ B: ['2019'] });
  });

  it('fails on an unknown vocabulary', () => {
    let added = mapping([voc('OTHER', ['1'])], [], {});
    expect(() => target().addMapping(added)).toThrowError(/must already exist, but OTHER does not/);
  });

  it('reports all unknown vocabularies', () => {
    let added = mapping([voc('OTHER2', ['1']), voc('OTHER1', ['1'])], [], {});
    expect(() => target().addMapping(added)).toThrowError(/but OTHER1, OTHER2 do not/);
  });

  it('fails on different versions', () => {
    let added = mapping([voc(ICD10, ['2019'])], [], {});
    expect(() => target().addMapping(added)).toThrowError(/versions of vocabulary ICD10 do not match/);
  });
});

describe('remap', () => {
  it('formats updates and origins', () => {
    expect(
      formatVocabularyUpdate({
        kind: 'origin',
        vocId: ICD10,
        version: '2019',
        from: { origin: 'non-umls', revision: 1 },
        to: { origin: 'non-umls', revision: 2 },
      }),
    ).toBe('ICD10 2019 (revision 1 → revision 2)');
    expect(formatVocabularyUpdate({ kind: 'dropped', vocId: ICD10, version: '1998' })).toBe('ICD10 −1998');
    expect(formatVocabularyUpdate({ kind: 'customized', vocId: ICD10 })).toBe('ICD10 standard → custom');
    expect(formatVocabularyUpdate({ kind: 'normalized', vocId: ICD10 })).toBe('ICD10 custom → standard');
    expect(formatOrigin({ origin: 'umls', release: '2025AB' })).toBe('UMLS 2025AB');
    expect(formatOrigin({ origin: 'non-umls', revision: 0 })).toBe('no revision');
    expect(formatOrigin({ origin: 'custom' })).toBe('custom');
  });

  it('replaces the mapping by the remapped one and reports what changed', async () => {
    let m = mapping(
      [voc(ICD10, ['1998'])],
      [concept('K', { ICD10: [['A', ['1998']]] })],
      { ICD10: [code('A', meaning(['1998'], 'a'))] },
    );
    let remapped = mapping(
      [voc(ICD10, ['2019'])],
      [concept('K', { ICD10: [['A', ['2019']]] })],
      { ICD10: [code('A', meaning(['2019'], 'a', { custom: true }))] },
    );
    let report: RemapReport = {
      updates: [
        { kind: 'added', vocId: ICD10, version: '2019' },
        { kind: 'dropped', vocId: ICD10, version: '1998' },
      ],
      normalized: [],
      added: [{ vocId: ICD10, codeId: 'C', versions: ['2019'] }],
      removed: [{ vocId: ICD10, codeId: 'B', versions: ['2019'] }],
      customized: [],
      moved: [],
      stateChanged: [],
      meaningChanged: [],
      ambiguous: [],
    };
    let api = {
      remap: jasmine.createSpy('remap').and.resolveTo({ mapping: remapped.toData(), report }),
    } as unknown as Pick<ApiService, 'remap'>;
    let result = await fetchRemap(api, m);
    let messages = new Messages();
    applyRemap(m, result, messages);
    expect(m.codes[ICD10]['A']).toEqual(code('A', meaning(['2019'], 'a', { custom: true })));
    expect(plain(m.concepts['K'].codes[ICD10])).toEqual({ A: ['2019'] });
    expect(messages.heading).toBe('Remap ICD10 +2019, ICD10 −1998');
    expect(messages.all().map((m) => `${m.summary()}: ${m.details().join('; ')}`)).toEqual([
      '1 code no longer available, removed: ICD10: B (2019)',
      '1 code added (new in the version of the vocabulary): ICD10: C (2019)',
    ]);
  });
});
