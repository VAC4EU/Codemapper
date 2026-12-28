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

import { firstValueFrom } from 'rxjs';
import { Injectable } from '@angular/core';
import { HttpParams } from '@angular/common/http';
import { Observable } from 'rxjs';
import { map, shareReplay, switchMap } from 'rxjs/operators';
import { HttpClient } from '@angular/common/http';
import { environment } from '../../../src/environments/environment';
import type { CodeMatchGroup } from './generated/CodeMatchGroup';
import type { ConceptsCodes as WireConceptsCodes } from './generated/ConceptsCodes';
import type { DatabaseCodes } from './generated/DatabaseCodes';
import type { ImportedCode } from './generated/ImportedCode';
import {
  MappingData,
  mappingFromWire,
  WireMapping,
  WireVocabulary,
  Vocabularies,
  mappingToWire,
  vocabulariesFromWire,
  VocabularyId,
  VocabularyVersion,
  ConceptId,
  Concept,
  ConceptsCodes,
  conceptsCodesFromWire,
  Code,
  Codes,
  importedCode,
  CodeId,
  ServerInfo,
  Span,
} from './mapping-data';
import { AllTopics0 } from './review';
import { urlEncodedOptions } from '../app.module';
import { MappingInfo } from './persistency.service';
import type { RemapResult, VocabularyUpdate } from './remap';
import type { RemapResponse } from './generated/RemapResponse';
import type { ServerVocabulary } from './generated/ServerVocabulary';

export interface TypesInfo {
  ignoreTermTypes: string[];
  ignoreSemanticTypes: string[];
}

export const EMPTY_TYPES_INFO: TypesInfo = {
  ignoreTermTypes: [],
  ignoreSemanticTypes: [],
};

export interface CsvFilter {
  type: string;
  eventAbbreviation: string;
  system: string;
}

export function csvFilter(mappingInfo: MappingInfo): CsvFilter | null {
  if (mappingInfo.meta.type === null || mappingInfo.meta.system === null)
    return null;
  return {
    type: mappingInfo.meta.type,
    eventAbbreviation: mappingInfo.mappingName,
    system: mappingInfo.meta.system,
  };
}

@Injectable({
  providedIn: 'root',
})
export class ApiService {
  private lookupUrl: string = `${environment.apiUrl}/lookup`;
  private autocompleteUrl: string = `${this.lookupUrl}/autocomplete-code`;
  private searchUtsUrl: string = `${this.lookupUrl}/search-uts`;
  private conceptsUrl: string = `${this.lookupUrl}/concepts`;
  private codesUrl: string = `${this.lookupUrl}/codes`;
  private vocabulariesUrl: string = `${this.lookupUrl}/vocabularies`;
  private broaderConceptsUrl: string = `${this.lookupUrl}/concepts/broader`;
  private narrowerConceptsUrl: string = `${this.lookupUrl}/concepts/narrower`;
  private descendantsUrl: string = `${this.lookupUrl}/descendants`;
  private remapUrl: string = `${this.lookupUrl}/remap`;
  private vocabularyUpdatesUrl: string = `${this.lookupUrl}/vocabulary-updates`;
  private serverInfoUrl: string = `${environment.apiUrl}/server-info`;
  private importCsvUrl: string = `${environment.apiUrl}/mappings/import-csv`;
  public codeListsUrl: string = `${environment.apiUrl}/mappings/code-lists-csv`;
  private reviewUrl: string = `${environment.apiUrl}/review`;
  private peregrineIndexUrl: string = `${environment.peregrineUrl}/index`;

  /** Of the standard vocabularies on the server that have one */
  readonly vocabularyDescriptions: Observable<{ [key: VocabularyId]: string }>;

  constructor(private http: HttpClient) {
    this.vocabularyDescriptions = this.serverVocabularies([]).pipe(
      map((vocs) => {
        let descriptions: { [key: VocabularyId]: string } = {};
        for (let [id, voc] of Object.entries(vocs)) {
          if (voc.description) descriptions[id] = voc.description;
        }
        return descriptions;
      }),
      shareReplay(1),
    );
  }

  /** The given standard vocabularies that exist, or all */
  serverVocabularies(
    vocIds: VocabularyId[] = [],
  ): Observable<{ [key: VocabularyId]: ServerVocabulary }> {
    let params = new HttpParams();
    for (let vocId of vocIds) {
      params = params.append('vocIds', vocId);
    }
    return this.http.get<{ [key: VocabularyId]: ServerVocabulary }>(
      this.vocabulariesUrl,
      { params },
    );
  }

  autocompleteCode(
    vocIds: VocabularyId[],
    query: string,
  ): Observable<CodeMatchGroup[]> {
    let params = new HttpParams().set('str', query);
    for (let vocId of vocIds) {
      params = params.append('vocIds', vocId);
    }
    return this.http.get<CodeMatchGroup[]>(this.autocompleteUrl, {
      params,
    });
  }

  /** `codes` are the codes by the version to find their descendants in */
  descendants(
    vocId: string,
    codes: { [key: VocabularyVersion]: CodeId[] },
  ): Observable<Descendants> {
    return this.http
      .post<WireDescendants>(this.descendantsUrl, { vocId, codes })
      .pipe(
        map((wire) => {
          let descendants: Descendants = {};
          for (let [code, descs] of Object.entries(wire)) {
            descendants[code] = Object.entries(descs).map(([id, imported]) =>
              importedCode(id, imported),
            );
          }
          return descendants;
        }),
      );
  }

  searchUts(
    query: string,
    vocIds: VocabularyId[],
    info: TypesInfo,
  ): Observable<ConceptsCodes> {
    return this.http
      .post<string[]>(this.searchUtsUrl, { query })
      .pipe(switchMap((cuis) => this.concepts(cuis, vocIds, info)));
  }

  /** The concepts with codes in the vocabularies, without those whose
   * semantic types are all ignored by `info` */
  private postConcepts(
    url: string,
    cuis: ConceptId[],
    vocIds: VocabularyId[],
    info: TypesInfo | null,
  ): Observable<ConceptsCodes> {
    let body = { cuis, vocIds, ignoreSemanticTypes: info?.ignoreSemanticTypes ?? null };
    return this.http.post<WireConceptsCodes>(url, body).pipe(map(conceptsCodesFromWire));
  }

  broaderConcepts(
    conceptId: ConceptId,
    vocIds: VocabularyId[],
    info: TypesInfo,
  ): Observable<ConceptsCodes> {
    return this.postConcepts(this.broaderConceptsUrl, [conceptId], vocIds, info);
  }

  narrowerConcepts(
    conceptId: ConceptId,
    vocIds: VocabularyId[],
    info: TypesInfo,
  ): Observable<ConceptsCodes> {
    return this.postConcepts(this.narrowerConceptsUrl, [conceptId], vocIds, info);
  }

  /** The given standard vocabularies that exist, or all */
  vocabularies(vocIds: VocabularyId[] = []): Observable<Vocabularies> {
    return this.serverVocabularies(vocIds).pipe(
      map((vocs) => {
        let wire: { [key: VocabularyId]: WireVocabulary } = {};
        for (let [id, { versions }] of Object.entries(vocs)) {
          wire[id] = { description: null, custom: false, versions };
        }
        return vocabulariesFromWire(wire);
      }),
    );
  }

  vocabularyCsvUrl(
    vocId: VocabularyId,
    version: VocabularyVersion,
    content: 'codes' | 'hierarchy' | 'concepts',
  ): string {
    let vocabulary = encodeURIComponent(`${vocId}@${version}`);
    return `${environment.apiUrl}/vocabularies/${vocabulary}/${content}?format=csv`;
  }

  /** The mapping in the versions of its vocabularies on the server */
  async remap(mapping: MappingData): Promise<RemapResult> {
    let res = await firstValueFrom(
      this.http.post<RemapResponse>(this.remapUrl, { mapping: mappingToWire(mapping) }),
    );
    return { mapping: mappingFromWire(res.mapping), report: res.report };
  }

  /** The changes of the standard vocabularies on the server */
  async vocabularyUpdates(vocabularies: Vocabularies): Promise<VocabularyUpdate[]> {
    let wire: { [key: VocabularyId]: WireVocabulary } = {};
    for (let { id, ...voc } of Object.values(vocabularies)) {
      wire[id] = voc;
    }
    return firstValueFrom(
      this.http.post<VocabularyUpdate[]>(this.vocabularyUpdatesUrl, { vocabularies: wire }),
    );
  }

  async concepts(
    cuis: ConceptId[],
    vocIds: VocabularyId[],
    info: TypesInfo,
  ): Promise<ConceptsCodes> {
    return firstValueFrom(this.postConcepts(this.conceptsUrl, cuis, vocIds, info));
  }

  /** The codes in all versions of the vocabulary that have them, with their
   * concepts in each version */
  async lookupCodes(codes: CodeId[], vocId: VocabularyId): Promise<DatabaseCodes> {
    return firstValueFrom(this.http.post<DatabaseCodes>(this.codesUrl, { vocId, codes }));
  }

  concept(
    cui: ConceptId,
    vocIds: VocabularyId[],
  ): Observable<[Concept, Codes]> {
    return this.postConcepts(this.conceptsUrl, [cui], vocIds, null).pipe(
      map(({ concepts, codes }) => {
        let concept = concepts[cui];
        if (concept === undefined) {
          throw new Error(`unknown concept ${cui}`);
        }
        return [concept, codes];
      }),
    );
  }

  allTopics(mappingShortkey: string): Observable<AllTopics0> {
    let url = `${this.reviewUrl}/topics/${mappingShortkey}`;
    return this.http.get<AllTopics0>(url);
  }

  saveAllTopics(
    mappingShortkey: string,
    allTopics: AllTopics0,
  ): Observable<any> {
    let url = `${this.reviewUrl}/topics/${mappingShortkey}`;
    return this.http.post(url, { allTopics });
  }

  newTopic(
    mappingShortkey: string,
    cui: ConceptId | null,
    voc: VocabularyId | null,
    code: CodeId | null,
    heading: string,
  ): Observable<number> {
    let url = `${this.reviewUrl}/topic/${mappingShortkey}`;
    let params = new HttpParams();
    if (cui) {
      params = params.set('cui', cui);
    }
    if (voc) {
      params = params.set('sab', voc);
    }
    if (code) {
      params = params.set('code', code);
    }
    return this.http.post<number>(url, { heading }, { params });
  }

  newMessage(
    mappingShortkey: string,
    topicId: number,
    content: string,
  ): Observable<Object> {
    let url = `${this.reviewUrl}/message/${mappingShortkey}/${topicId}`;
    return this.http.post(url, { content });
  }

  editMessage(
    mappingShortkey: string,
    topicId: number,
    messageId: number,
    content: string,
  ) {
    let url = `${this.reviewUrl}/message/${mappingShortkey}/${topicId}`;
    return this.http.put(url, { messageId, content });
  }

  markAsRead(mappingShortkey: string, topicId: number): Observable<Object> {
    let url = `${this.reviewUrl}/topic-mark-read/${mappingShortkey}/${topicId}`;
    return this.http.post(url, null, {});
  }

  resolveTopic(mappingShortkey: string, topicId: number): Observable<Object> {
    let url = `${this.reviewUrl}/topic-resolve/${mappingShortkey}/${topicId}`;
    return this.http.post(url, null, {});
  }

  serverInfo(): Observable<ServerInfo> {
    return this.http.get<ServerInfo>(this.serverInfoUrl);
  }

  importCsvContent(
    csvContent: string,
    commentColumns: string[],
    format: string,
    ignoreTermTypes: string[],
    filter: CsvFilter | null,
  ): Observable<ImportResult> {
    let url = this.importCsvUrl;
    let body = {
      format,
      csvContent,
      commentColumns,
      ignoreTermTypes,
      filterSystem: filter?.system ?? null,
      filterEventAbbreviation: filter?.eventAbbreviation ?? null,
      filterType: filter?.type ?? null,
    };
    return this.http.post<ImportResult>(url, body);
  }

  importCsv(
    csv: File,
    commentColumns: string[],
    format: string,
    ignoreTermTypes: string[],
    filter: CsvFilter | null,
  ): Observable<ImportedMapping> {
    let api = this;
    return new Observable((subscriber) => {
      var reader = new FileReader();
      reader.onload = function () {
        let csvContent = reader.result;
        if (typeof csvContent == 'string') {
          api
            .importCsvContent(
              csvContent,
              commentColumns,
              format,
              ignoreTermTypes,
              filter,
            )
            .subscribe({
              next: (res) => {
                if (res.success && res.imported) {
                  subscriber.next({
                    ...res.imported,
                    mapping: mappingFromWire(res.imported.mapping),
                  });
                } else {
                  console.error('IMPORT ERROR RESULT', res);
                  let msg = (res as any).error || JSON.stringify(res);
                  subscriber.error('Could not import CSV: ' + msg);
                }
              },
              error: (err) => {
                  console.error('IMPORT ERROR', err);
                  let msg = (err as any).error || (err as any).message || JSON.stringify(err);
                  subscriber.error('Could not import CSV: ' + msg);
              },
            });
        }
      };
      reader.readAsText(csv);
    });
  }

  downloadCsv(
    projectName: string,
    mappingConfigs: string[],
    content: string,
    filename: string,
    tags?: string[],
    codingSystems?: string[],
    descendantCodingSystems?: string[],
  ): Observable<string> {
    let body = {
      content,
      filename,
      project: projectName,
      mappings: mappingConfigs,
      filterTags: tags !== undefined,
      tags: tags ?? [],
      filterCodingSystems: codingSystems !== undefined,
      codingSystems: codingSystems ?? [],
      filterDescendants: descendantCodingSystems !== undefined,
      descendantCodingSystems: descendantCodingSystems ?? [],
    };
    return this.http.post(this.codeListsUrl, body, { responseType: 'text' });
  }

  async peregrineIndex(text: string): Promise<Span[]> {
    let normalize = (text: string) => {
      // Python: print "".join(r"\u%x" % ord(c) for c in u"–—")
      return text
        .replace(/\s/g, ' ')
        .replace(/[\u201e\u201c\u201d]/g, '"')
        .replace(/[\u201a\u2018\u2019\u0060]/g, "'")
        .replace(/[\u2013\u2014]/g, '-')
        .replace(/[\u2265]/g, '>')
        .replace(/[\u2264]/g, '<')
        .replace(/[\u2264]/g, '<')
        .replace(/[\u2022]/g, '*')
        .replace(/[\u00e8\u00e9]/g, 'e')
        .replace(/[\u00e0\u00e1]/g, 'e');
    };
    let body = new URLSearchParams();
    body.append('text', normalize(text));
    let res = await firstValueFrom(
      this.http.post<PeregrineResult>(
        this.peregrineIndexUrl,
        body,
        urlEncodedOptions,
      ),
    );
    if (res.status != 0) {
      console.log('error searching concepts with peregrine', res);
      throw new Error('error searching concepts with peregrine');
    }
    return res.spans;
  }
}

interface PeregrineResult {
  status: number;
  spans: Span[];
}

interface ImportResult {
  success: boolean;
  imported: ImportedMappingWire | null;
  error: string | null;
}

interface ImportedMappingWire {
  mapping: WireMapping;
  allTopics: AllTopics0;
  warnings: string[];
}

export interface ImportedMapping {
  mapping: MappingData;
  allTopics: AllTopics0;
  warnings: string[];
  warning?: string;
}

export type Descendants = { [key: CodeId]: Code[] };

type WireDescendants = { [key: CodeId]: { [key: CodeId]: ImportedCode } };
