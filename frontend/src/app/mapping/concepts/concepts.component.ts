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
  Component,
  TemplateRef,
  Input,
  Output,
  EventEmitter,
  OnInit,
  OnChanges,
  SimpleChanges,
  viewChild,
  signal,
  effect,
  input,
  computed,
} from '@angular/core';
import {
  debounceTime,
  catchError,
  distinctUntilChanged,
  switchMap,
  map,
} from 'rxjs/operators';
import { ConceptsTableComponent } from '../concepts-table/concepts-table.component';
import { FormControl } from '@angular/forms';
import { MatDialog, MatDialogRef } from '@angular/material/dialog';
import { TagsDialogComponent } from '../tags-dialog/tags-dialog.component';
import { ConceptsDialogComponent } from '../concepts-dialog/concepts-dialog.component';
import {
  Concept,
  Concepts,
  Codes,
  Indexing,
  VocabularyId,
  Vocabularies,
  filterConcepts,
  ServerInfo,
  ConceptId,
  CodeId,
  Code,
  Tag,
  codeView,
  VocabularyOrders,
  vocabularyOrders,
  importedCode,
} from '../mapping-data';
import { AllTopics, ReviewOperation } from '../review';
import { ApiService, csvFilter, TypesInfo } from '../api.service';
import { fetchVocabularyUpdates, formatVocabularyUpdate } from '../remap';
import * as ops from '../operations';
import { firstValueFrom, of } from 'rxjs';
import { MappingInfo } from '../persistency.service';
import { MappingState } from '../mapping-state';
import { MatPaginator, PageEvent } from '@angular/material/paginator';
import {
  EMPTY_FILTER,
  Facet,
  Filter,
  NO_TAG,
  canonicalTags,
  conceptCodeTags,
  tagsFacet,
} from '../filter';
import type { CodeMatchGroup } from '../generated/CodeMatchGroup';

@Component({
  selector: 'concepts',
  templateUrl: './concepts.component.html',
  styleUrls: ['./concepts.component.scss'],
  standalone: false,
})
export class ConceptsComponent implements OnInit, OnChanges {
  state = input.required<MappingState>();
  @Input({ required: true }) info!: MappingInfo;
  @Input({ required: true }) vocabularies!: Vocabularies;
  @Input({ required: true }) serverInfo!: ServerInfo;
  @Input() allTopics: AllTopics = new AllTopics();
  @Input() userCanEdit: boolean = false;

  @Input() highlightId: ConceptId | null = null;
  @Output() run = new EventEmitter<ops.Operation>();
  @Output() reviewRun = new EventEmitter<ReviewOperation>();

  table = viewChild.required<ConceptsTableComponent>('conceptsTable');
  paginator = viewChild.required(MatPaginator);

  codeSearchQueryControl = new FormControl('');
  codeMatches: CodeMatchGroup[] = [];
  dialogRef: MatDialogRef<any, any> | null = null;
  conceptsFilter = signal<Filter>(EMPTY_FILTER);

  PAGE_SIZE = 50;
  pagesInfo = '';

  hasSelectedConcepts = computed(
    () => this.table().selectedFiltered().length > 0,
  );

  ngOnChanges(changes: SimpleChanges) {
    if (changes['highlightId'] && this.highlightId) {
      this.clearFilter();
      setTimeout(() => {
        this.table().highlightById(this.highlightId!);
      });
    }
  }

  ngAfterViewInit() {
    this.setPageInfo({
      length: Object.keys(this.state().mapping.concepts).length,
      pageIndex: 0,
      pageSize: this.PAGE_SIZE,
    });
  }

  constructor(
    private dialog: MatDialog,
    private api: ApiService,
  ) {
    effect(() => {
      this.conceptsFilter();
      this.setPageInfo(this.paginator());
    });
  }


  get numConcepts(): number {
    return Object.keys(this.state().mapping.concepts).length;
  }

  clearFilter() {
    this.conceptsFilter.set(EMPTY_FILTER);
  }

  orders = computed<VocabularyOrders>(() =>
    vocabularyOrders(this.state().mapping.vocabularies),
  );

  conceptsFacets = (): Facet[] => {
    let mapping = this.state().mapping;
    let orders = vocabularyOrders(mapping.vocabularies);
    let tags = Object.values(mapping.concepts)
      .flatMap((concept) => conceptCodeTags(concept.codes, mapping.codes, orders))
      .filter((tag) => tag != NO_TAG);
    return [tagsFacet(canonicalTags(tags))];
  };

  setPageInfo(
    page: PageEvent | { length: number; pageIndex: number; pageSize: number },
  ) {
    let numPages = Math.ceil(page.length / page.pageSize);
    this.pagesInfo = `${page.pageIndex + 1} of ${numPages}`;
  }

  openDialog(templateRef: TemplateRef<any>) {
    this.dialogRef = this.dialog.open(templateRef, {
      width: '700px',
    });
  }

  ngOnInit() {
    this.codeSearchQueryControl.valueChanges
      .pipe(
        debounceTime(250),
        distinctUntilChanged(),
        switchMap((query: string | null) => {
          if (query == null || query == '') {
            return of([]);
          }
          let parts = query.split(':');
          let vocIds = this.vocIds();
          let query1 = query;
          if (parts.length > 1) {
            let voc = parts[0].toUpperCase();
            vocIds = vocIds.filter((id) => id == voc);
            query1 = parts.slice(1).join(':');
          }
          if (vocIds.length == 0) {
            return of([]);
          }
          return this.api
            .autocompleteCode(vocIds, query1)
            .pipe(
              map((cs) => cs.filter((c) => !this.inMapping(c))),
            )
            .pipe(
              catchError((err) => {
                console.error('Could not autocomplete code', err);
                return [];
              }),
            );
        }),
      )
      .subscribe((matches) => (this.codeMatches = matches));
  }

  vocIds = computed<VocabularyId[]>(() =>
    Object.keys(this.state().mapping.vocabularies),
  );

  private inMapping(match: CodeMatchGroup): boolean {
    let mapping = this.state().mapping;
    if (match.cui != null) return mapping.concepts[match.cui] !== undefined;
    return match.codes.every(
      (c) => mapping.codes[c.vocId]?.[c.id] !== undefined,
    );
  }

  selectAutocompleteCode(match: CodeMatchGroup, query: string) {
    if (match.cui == null) {
      this.addCodeWithoutConcept(match);
      return;
    }
    this.api
      .concept(match.cui, this.vocIds())
      .subscribe(([concept, codes]) =>
        this.confirmAddConceptsDialog(
          { [concept.id]: concept },
          codes,
          `Concept selected from code query ${query}`,
        ),
      );
  }

  private async addCodeWithoutConcept(match: CodeMatchGroup) {
    if (match.codes.length != 1) {
      throw new Error(`code match without concept with ${match.codes.length} codes`);
    }
    let { vocId, id } = match.codes[0];
    if (this.state().mapping.vocabularies[vocId] === undefined) {
      alert(`Vocabulary ${vocId} is not in the mapping`);
      return;
    }
    let found = await this.api.lookupCodes([id], vocId);
    let imported = found.codes[id];
    if (imported === undefined) {
      throw new Error(`code ${vocId}/${id}: in no version`);
    }
    let cuis = found.cuis[id];
    if (cuis !== undefined) {
      throw new Error(`code ${vocId}/${id}: in concepts in versions ${Object.keys(cuis).join(', ')}`);
    }
    let code = importedCode(id, imported);
    this.run.emit(
      new ops.AddUnassignedCodes({ [vocId]: [code] }).withAfterRunCallback(() => {
        this.codeMatches = [];
        this.codeSearchQueryControl.setValue('');
      }),
    );
  }

  showComments() {
    console.log('show comments');
  }

  delete(concepts: Concept[]) {
    if (concepts.length == 0) return;
    this.run.emit(new ops.RemoveConcepts(concepts.map((c) => c.id)));
  }

  addConcepts(selected: Concept[], codes: Codes) {
    let concepts: Concepts = {};
    for (let concept of selected) {
      concepts[concept.id] = concept;
    }
    let ids = selected.map((c) => c.id);
    this.run.emit(
      new ops.AddConcepts(concepts, codes).withAfterRunCallback(() => {
        setTimeout(() => {
          this.table().setSelected(ids);
          if (ids.length > 0) this.showConcept(ids[0]);
        });
        this.codeMatches = [];
        this.codeSearchQueryControl.setValue('');
      }),
    );
  }

  private showConcept(id: ConceptId) {
    if (this.table().filteredConcepts.some((c) => c.id == id)) {
      this.table().highlightById(id);
    } else {
      // the new concept does not match the filter
      this.clearFilter();
      setTimeout(() => this.table().highlightById(id));
    }
  }

  confirmAddConceptsDialog(concepts: Concepts, codes: Codes, title: string) {
    let currentCuis = Object.keys(this.state().mapping.concepts);
    return this.dialog
      .open(ConceptsDialogComponent, {
        data: {
          title,
          action: 'Add selected concepts',
          concepts: filterConcepts(concepts, currentCuis),
          codes,
          vocabularies: this.vocIds(),
          orders: this.orders(),
        },
      })
      .afterClosed()
      .subscribe((selected) => {
        if (selected) this.addConcepts(selected, codes);
      });
  }

  searchAddConcepts(query: string, info: TypesInfo) {
    this.api
      .searchUts(query, this.vocIds(), info)
      .subscribe(({ concepts, codes }) =>
        this.confirmAddConceptsDialog(
          concepts,
          codes,
          `Concepts matching query "${query}"`,
        ),
      );
  }
  //
  // searchAddCodes(query : string, voc: VocabularyId) {
  //   this.api.autocompleteCode(voc, query)
  //     .subscribe(concepts =>
  //       this.api.concepts(Object.keys(concepts), this.vocIds())
  //         .subscribe(({ concepts, codes }) =>
  //           this.confirmAddConceptsDialog(concepts, codes, `Codes matching ${query}`)))
  //   }
  // }

  broaderConcepts(concept: Concept, vocIds: VocabularyId[]) {
    this.api
      .broaderConcepts(concept.id, this.vocIds(), this.state().mapping.meta)
      .subscribe(({ concepts, codes }) =>
        this.confirmAddConceptsDialog(
          concepts,
          codes,
          `Concepts broader than ${concept.name ?? concept.id}`,
        ),
      );
  }

  narrowerConcepts(concept: Concept, vocIds: VocabularyId[]) {
    this.api
      .narrowerConcepts(concept.id, this.vocIds(), this.state().mapping.meta)
      .subscribe(({ concepts, codes }) =>
        this.confirmAddConceptsDialog(
          concepts,
          codes,
          `Concepts narrower than ${concept.name ?? concept.id}`,
        ),
      );
  }

  showTagsDialog(concepts: Concept[]) {
    let mapping = this.state().mapping;
    let currentTags = new Set(
      concepts.flatMap((c) =>
        Object.entries(c.codes).flatMap(([vocId, codeIds]) =>
          Array.from(codeIds).flatMap(
            ([codeId, versions]) =>
              codeView(mapping.codes[vocId][codeId], mapping.order(vocId), versions).tag,
          ),
        ),
      ),
    );
    let preselectTag =
      currentTags.size == 1 ? currentTags.values().next().value : null;
    let config = {
      data: {
        tag: preselectTag,
        heading: `Tag all codes in ${concepts.length} concepts`,
        allowedTags: mapping.meta.allowedTags,
      },
      width: '40em',
    };
    this.dialog
      .open(TagsDialogComponent, config)
      .afterClosed()
      .subscribe((tag) => {
        if (tag !== undefined) {
          let { codeTags, conflicts } = ops.assignConceptsTags(
            concepts.map((c) => c.id),
            mapping,
            tag,
          );
          if (Object.keys(conflicts).length > 0) {
            let infos: string[] = [];
            for (let [vocId, forVoc] of Object.entries(conflicts)) {
              for (let [codeId, tag] of Object.entries(forVoc)) {
                let tagInfo = tag ? `tagged as "${tag}"` : 'not tagged';
                infos.push(`- ${vocId} in ${codeId} is ${tagInfo}`);
              }
            }
            let [s1, s2] = tag ? ["to tag", ` as "${tag}"`] : ["to remove the tag from", ""];
            if (
              !confirm(
                `You are about ${s1} all codes that are associated with the selected concepts${s2}. Some codes are also associated with other concepts, and already have a different tagging:\n\n${infos.join('\n')}.\n\nApplying the tag will also change the tagging of the code in the other concepts. Do you want to proceed?`,
              )
            ) {
              return;
            }
          }
          this.run.emit(new ops.CodesSetTag(codeTags));
        }
      });
  }

  async addIndexing(indexing: Indexing) {
    let ids = indexing.concepts.map((c) => c.id);
    let { concepts, codes } = await this.api.concepts(
      ids,
      this.vocIds(),
      this.state().mapping.meta,
    );
    this.run.emit(new ops.AddConcepts(concepts, codes));
  }

  csvImportFile: File | null = null;

  handleCsvFileInput(event: Event) {
    const input = event.target as HTMLInputElement;
    this.csvImportFile = null;
    if (input.files) {
      if (input.files.length == 1) {
        this.csvImportFile = input.files[0];
      }
    }
  }

  async importCsv(file: File, applyFilter: boolean, format: string) {
    if (this.state().stacks.hasUndo()) {
      alert('You cannot undo this operation, please save your mapping before');
      return;
    }
    let updates = await fetchVocabularyUpdates(this.api, this.state().mapping);
    if (updates.length) {
      alert(
        'Mapping needs to be remapped first: ' +
          updates.map(formatVocabularyUpdate).join(', '),
      );
      return;
    }
    try {
      let filter = applyFilter ? csvFilter(this.info) : null;
      let imported = await firstValueFrom(
        this.api.importCsv(file, [], format, [], filter),
      );
      let messages: string[] = [];
      messages.push(
        'Please confirm the imported codes. They are structured here by the concepts to which they are associated in the mapping.',
      );
      messages.push(
        'Codes that are associated with these concepts in other coding systems will be disabled.',
      );
      if (imported.warnings.length) {
        let warnings = imported.warnings.map((s) => `${s}. `).join('');
        messages.push(warnings);
      }
      this.csvImportFile = null;
      let mapping = imported.mapping;
      this.dialog
        .open(ConceptsDialogComponent, {
          data: {
            title: 'Confirm import',
            messages,
            action: 'Ok',
            concepts: mapping.concepts,
            codes: mapping.codes,
            vocabularies: Object.keys(imported.mapping.vocabularies),
            orders: vocabularyOrders(imported.mapping.vocabularies),
            allTopics: imported.allTopics,
            showConceptSelectors: false,
          },
          width: '80em',
        })
        .afterClosed()
        .subscribe((selected) => {
          if (selected) this.run.emit(new ops.AddMapping(mapping));
        });
    } catch (err) {
      console.error('Could not import codelist', err);
      let msg =
        typeof err == 'string'
          ? err
          : ((err as any).error ??
            'Could not import codelist: unknown error (see console)');
      alert(msg);
    }
  }
}
