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

import * as ops from './operations';
import { assignConceptsTags } from './operations';
import { codeVersions, conceptsCodeIds, getVersions, VocabularyId } from './mapping-data';
import { Mapping } from './mapping';
import { MappingState } from './mapping-state';
import { Messages } from './messages';
import { AllTopics } from './review';
import { code, concept, mapping, meaning, plain, voc } from './spec-helpers';

const V = 'V';

/** C1 has a in both versions, C2 has a in 2019 and b; b has the tag narrow */
function tagged(): Mapping {
  return mapping(
    [voc(V, ['2019', '1998'])],
    [
      concept('C1', { V: [['a', ['2019', '1998']]] }),
      concept('C2', { V: [['a', ['2019']], ['b', ['2019']]] }),
    ],
    { V: [code('a', meaning(['2019', '1998'], 'a')), code('b', meaning(['2019'], 'b', { tag: 'narrow' }))] },
  );
}

describe('assignConceptsTags', () => {
  it('tags the codes of the selected concepts in the versions of their links', () => {
    let { codeTags, conflicts } = assignConceptsTags(['C1'], tagged(), 'possible');
    expect(codeTags).toEqual({ V: { a: { versions: ['2019', '1998'], tag: 'possible' } } });
    expect(conflicts).toEqual({});
  });

  it('reports codes tagged differently in other concepts', () => {
    let m = tagged();
    m.setCodeState(V, 'a', ['2019'], { tag: 'exclude' });
    let { conflicts } = assignConceptsTags(['C1'], m, 'possible');
    expect(conflicts).toEqual({ V: { a: 'exclude' } });
  });

  it('does not report codes with the same tag or no tag', () => {
    let { conflicts } = assignConceptsTags(['C2'], tagged(), 'narrow');
    expect(conflicts).toEqual({});
  });

  it('returns nothing without selected concepts', () => {
    expect(assignConceptsTags([], tagged(), 'narrow')).toEqual({ codeTags: {}, conflicts: {} });
  });
});

/** The versions of codes that are neither in a concept nor without concept */
function orphanVersions(m: Mapping): string[] {
  let assigned = conceptsCodeIds(m.concepts);
  let orphans: string[] = [];
  for (let [vocId, codes] of Object.entries(m.codes)) {
    for (let c of Object.values(codes)) {
      for (let version of codeVersions(c)) {
        let inConcept = getVersions(assigned, vocId, c.id).has(version);
        if (!inConcept && !m.isUnassigned(vocId, c.id, version)) {
          orphans.push(`${vocId} ${c.id} ${version}`);
        }
      }
    }
  }
  return orphans;
}

describe('operations on versions', () => {
  /** C1 has a in both versions and the custom code w in 1998; u is without
   * concept in 1998 and in C2 in 2019 */
  function mkState(): MappingState {
    return new MappingState(
      mapping(
        [voc(V, ['2019', '1998'])],
        [
          concept('C1', { V: [['a', ['2019', '1998']], ['w', ['1998']]] }),
          concept('C2', { V: [['u', ['2019']]] }),
        ],
        {
          V: [
            code('a', meaning(['2019', '1998'], 'a')),
            code('w', meaning(['1998'], 'w', { custom: true })),
            code('u', meaning(['2019', '1998'], 'u')),
          ],
        },
        { V: [['u', ['1998']]] },
      ),
    );
  }

  function run(state: MappingState, op: ops.Operation) {
    state.run(op, new AllTopics(), new Messages());
    expect(orphanVersions(state.mapping)).toEqual([]);
  }

  function undo(state: MappingState) {
    state.undo(new AllTopics(), new Messages());
    expect(orphanVersions(state.mapping)).toEqual([]);
  }

  function codeIds(state: MappingState, vocId: VocabularyId = V): string[] {
    return Object.keys(state.mapping.codes[vocId] ?? {}).sort();
  }

  it('removing a concept trims the versions of its codes, and undo restores them', () => {
    let state = mkState();
    run(state, new ops.RemoveConcepts(['C2']));
    expect(state.mapping.codes[V]['u'].meanings).toEqual([meaning(['1998'], 'u')]);
    run(state, new ops.RemoveConcepts(['C1']));
    expect(codeIds(state)).toEqual(['u']);
    undo(state);
    undo(state);
    expect(codeIds(state)).toEqual(['a', 'u', 'w']);
    expect(state.mapping.codes[V]['u'].meanings).toEqual([meaning(['2019', '1998'], 'u')]);
    expect(plain(state.mapping.concepts['C1'].codes[V])).toEqual({ a: ['1998', '2019'], w: ['1998'] });
  });

  it('adds and removes regular codes without concept', () => {
    let state = mkState();
    run(state, new ops.AddUnassignedCodes({ V: [code('b', meaning(['2019'], 'b'))] }));
    expect(plain(state.mapping.unassigned[V])).toEqual({ u: ['1998'], b: ['2019'] });
    undo(state);
    expect(plain(state.mapping.unassigned[V])).toEqual({ u: ['1998'] });
    expect(state.mapping.codes[V]['b']).toBeUndefined();
    run(state, new ops.RemoveUnassignedCodes({ V: [['u', ['1998']]] }));
    expect(state.mapping.codes[V]['u'].meanings).toEqual([meaning(['2019'], 'u')]);
    undo(state);
    expect(state.mapping.codes[V]['u'].meanings).toEqual([meaning(['2019', '1998'], 'u')]);
  });

  it('rejects adding a code in a version that is already in the mapping', () => {
    let state = mkState();
    spyOn(window, 'alert');
    state.run(
      new ops.AddUnassignedCodes({ V: [code('a', meaning(['2019'], 'a'))] }),
      new AllTopics(),
      new Messages(),
    );
    expect(window.alert).toHaveBeenCalled();
    expect(state.mapping.isUnassigned(V, 'a')).toBeFalse();
  });

  it('sets enabled in the meanings of the versions, and undo restores them', () => {
    let state = mkState();
    run(state, new ops.SetCodesEnabled(V, [['u', ['1998']]], false));
    expect(state.mapping.codes[V]['u'].meanings).toEqual([
      meaning(['2019', '1998'], 'u', { enabled: false }),
    ]);
    run(state, new ops.SetCodesEnabled(V, [['a', ['1998']]], false));
    expect(state.mapping.codes[V]['a'].meanings).toEqual([meaning(['2019', '1998'], 'a', { enabled: false })]);
    undo(state);
    undo(state);
    expect(state.mapping.codes[V]['u'].meanings).toEqual([meaning(['2019', '1998'], 'u')]);
  });

  it('tags codes in the versions of the same meaning', () => {
    let state = mkState();
    let meanings = [meaning(['2019'], 'u', { meaning: 1 }), meaning(['1998'], 'u')];
    state.mapping.codes[V]['u'].meanings = structuredClone(meanings);
    run(state, new ops.CodesSetTag({ V: { u: { versions: ['2019'], tag: 'narrow' } } }));
    expect(state.mapping.codes[V]['u'].meanings).toEqual([
      meaning(['2019'], 'u', { tag: 'narrow', meaning: 1 }),
      meaning(['1998'], 'u'),
    ]);
    undo(state);
    expect(state.mapping.codes[V]['u'].meanings).toEqual(meanings);
  });

  it('adding a concept keeps the state of versions of the same meaning', () => {
    let state = mkState();
    run(state, new ops.RemoveConcepts(['C2']));
    run(state, new ops.SetCodesEnabled(V, [['u', ['1998']]], false));
    let c3 = concept('C3', { V: [['u', ['2019']]] });
    // the server has u in 2019 and 1998 with the same meaning
    let u = { ...code('u', meaning(['2019'], 'u')), serverMeanings: [['2019', '1998']] };
    run(state, new ops.AddConcept(c3, { V: { u } }));
    expect(state.mapping.codes[V]['u'].meanings).toEqual([
      meaning(['2019', '1998'], 'u', { enabled: false }),
    ]);
  });

  it('adds, moves and removes the custom versions of a code', () => {
    let state = mkState();
    run(state, new ops.AddCustomCode(V, code('x', meaning(['2019', '1998'], 'x', { custom: true })), []));
    expect(plain(state.mapping.unassigned[V])['x']).toEqual(['1998', '2019']);
    run(state, new ops.EditCustomCode(V, 'x', 'x2', ['C1']));
    expect(state.mapping.isUnassigned(V, 'x')).toBeFalse();
    expect(plain(state.mapping.concepts['C1'].codes[V])['x']).toEqual(['1998', '2019']);
    expect(state.mapping.codes[V]['x'].custom!.term).toBe('x2');
    undo(state);
    expect(state.mapping.isUnassigned(V, 'x')).toBeTrue();
    expect(state.mapping.codes[V]['x'].custom!.term).toBe('x');
    run(state, new ops.RemoveCustomCode(V, 'x'));
    expect(state.mapping.codes[V]['x']).toBeUndefined();
    undo(state);
    expect(state.mapping.isUnassigned(V, 'x')).toBeTrue();
  });

  it('removing a custom code keeps its database versions', () => {
    let state = mkState();
    (state.mapping.codes[V]['w'].meanings ??= []).unshift(meaning(['2019'], 'w db'));
    state.mapping.concepts['C1'].codes[V].set('w', new Set(['2019', '1998']));
    run(state, new ops.RemoveCustomCode(V, 'w'));
    expect(state.mapping.codes[V]['w'].meanings).toEqual([meaning(['2019'], 'w db')]);
    expect(plain(state.mapping.concepts['C1'].codes[V])['w']).toEqual(['2019']);
  });

  it('removing a vocabulary removes its codes without concept, and undo restores them', () => {
    let state = mkState();
    run(state, new ops.DeleteVocabularies([V]));
    expect(state.mapping.unassigned[V]).toBeUndefined();
    undo(state);
    expect(plain(state.mapping.unassigned[V])).toEqual({ u: ['1998'] });
    expect(plain(state.mapping.concepts['C2'].codes[V])).toEqual({ u: ['2019'] });
  });
});
