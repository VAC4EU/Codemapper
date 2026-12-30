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

import type { ApiService } from './api.service';
import { Mapping } from './mapping';
import { MappingData, VocabularyOrigin } from './mapping-data';
import {
  CodeVersionsMessage,
  LinesMessage,
  Messages,
  NormalizedMessage,
  RemovedMessage,
} from './messages';
import type { RemapReport } from './generated/RemapReport';
import type { VocabularyUpdate } from './generated/VocabularyUpdate';

export type { RemapReport, VocabularyUpdate };

/** The mapping remapped by the server, and what changed */
export interface RemapResult {
  mapping: MappingData;
  report: RemapReport;
}

export function formatOrigin(origin: VocabularyOrigin): string {
  switch (origin.origin) {
    case 'umls':
      return `UMLS ${origin.release}`;
    case 'non-umls':
      return origin.revision == 0 ? 'no revision' : `revision ${origin.revision}`;
    case 'custom':
      return 'custom';
  }
}

export function formatVocabularyUpdate(update: VocabularyUpdate): string {
  switch (update.kind) {
    case 'added':
      return `${update.vocId} +${update.version}`;
    case 'dropped':
      return `${update.vocId} −${update.version}`;
    case 'origin':
      return `${update.vocId} ${update.version} (${formatOrigin(update.from)} → ${formatOrigin(update.to)})`;
    case 'removed':
      return `${update.vocId} removed`;
    case 'customized':
      return `${update.vocId} standard → custom`;
    case 'normalized':
      return `${update.vocId} custom → standard`;
  }
}

export async function fetchVocabularyUpdates(
  api: Pick<ApiService, 'vocabularyUpdates'>,
  mapping: MappingData,
): Promise<VocabularyUpdate[]> {
  return api.vocabularyUpdates(mapping.vocabularies);
}

export async function fetchRemap(
  api: Pick<ApiService, 'remap'>,
  mapping: MappingData,
): Promise<RemapResult> {
  return api.remap(mapping);
}

export function remapMessages(report: RemapReport, messages: Messages) {
  messages.heading = report.updates.length
    ? `Remap ${report.updates.map(formatVocabularyUpdate).join(', ')}`
    : 'Remap';
  let customized = report.updates.filter((u) => u.kind == 'customized').map((u) => u.vocId);
  messages.addNonEmpty(
    new LinesMessage("Vocabularies the server doesn't support anymore are custom now", customized, true),
  );
  let normalized = report.updates.filter((u) => u.kind == 'normalized').map((u) => u.vocId);
  messages.addNonEmpty(
    new LinesMessage('Custom vocabularies that the server supports are standard now', normalized, false),
  );
  messages.addNonEmpty(new RemovedMessage(report.removed));
  messages.addNonEmpty(
    new CodeVersionsMessage(report.customized, true, 'no longer available, now custom'),
  );
  messages.addNonEmpty(new NormalizedMessage(report.normalized));
  messages.addNonEmpty(
    new CodeVersionsMessage(report.added, false, 'added (new in the version of the vocabulary)'),
  );
  messages.addNonEmpty(new CodeVersionsMessage(report.moved, true, 'changed concepts'));
  messages.addNonEmpty(
    new CodeVersionsMessage(
      report.meaningChanged,
      true,
      'changed meaning, enabled and tag not taken over',
    ),
  );
  messages.addNonEmpty(
    new CodeVersionsMessage(
      report.stateChanged,
      true,
      'changed enabled or tag to agree with the latest version',
    ),
  );
  messages.addNonEmpty(
    new CodeVersionsMessage(
      report.ambiguous,
      true,
      'unassigned, in no concept because their best terms are in several concepts',
    ),
  );
}

/** Replaces the mapping's vocabularies, concepts and codes by the remapped ones */
export function applyRemap(mapping: Mapping, result: RemapResult, messages: Messages) {
  let remapped = structuredClone(result.mapping);
  mapping.vocabularies = remapped.vocabularies;
  mapping.concepts = remapped.concepts;
  mapping.codes = remapped.codes;
  mapping.unassigned = remapped.unassigned;
  remapMessages(result.report, messages);
}
