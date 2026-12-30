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

import { ViewChild, Component, Input, Output, EventEmitter, SimpleChanges, AfterViewInit, input, effect, signal, viewChild } from '@angular/core';
import { MatDialog } from '@angular/material/dialog';
import { MatPaginator, PageEvent } from '@angular/material/paginator';
import { Router } from '@angular/router';
import { Code, CodeId, Vocabulary, VocabularyId, VocabularyVersion, ConceptId, Tag, allMeanings, versionIds, codeVersions, importedCode } from '../mapping-data';
import { CodeRow } from '../mapping';
import * as ops from '../operations';
import { AllTopics, ReviewData, ReviewOperation } from '../review';
import { ApiService, Descendants } from '../api.service';
import { compareCodes } from '../sort.pipe';

import { CodeDialogComponent, WITHOUT_CONCEPT } from '../code-dialog/code-dialog.component';
import { TagsDialogComponent } from '../tags-dialog/tags-dialog.component';
import { CodesDialogComponent } from '../codes-dialog/codes-dialog.component';
import { CodesTableComponent, conceptFacet } from '../codes-table/codes-table.component';
import { MappingState } from '../mapping-state';
import { EMPTY_FILTER, Facet, Filter, canonicalTags, tagsFacet } from '../filter';
import { joinFragment } from '../navigate';

@Component({
    selector: 'codes',
    templateUrl: './codes.component.html',
    styleUrls: ['./codes.component.scss'],
    standalone: false
})
export class CodesComponent implements AfterViewInit {
  state = input.required<MappingState>();
  @Input() allTopics : AllTopics = new AllTopics();
  @Input() reviewData : ReviewData = new ReviewData();
  @Input() userCanEdit : boolean = false;
  @Input() activeVocabularyId : VocabularyId | null = null;
  @Input() highlightId : string | null = null;
  @Output() run = new EventEmitter<ops.Operation>();
  @Output() reviewRun : EventEmitter<ReviewOperation> = new EventEmitter();

  @ViewChild(CodesTableComponent) table! : CodesTableComponent;
  paginator = viewChild(MatPaginator);

  vocabularyId! : VocabularyId;
  vocabulary! : Vocabulary;
  codes : Code[] = [];
  vocabularyIds : VocabularyId[] = [];
  selected = signal<CodeRow[]>([]);
  numFilteredCodes = signal(0);
  codesFilter : Filter = EMPTY_FILTER;

  PAGE_SIZE = 50;
  pagesInfo = '';

  constructor(
    public dialog : MatDialog,
    private api : ApiService,
    private router : Router,
  ) { }

  ngOnInit() {
    if (!this.vocabularyId) {
      let vocIds = Object.keys(this.state().mapping.vocabularies);
      vocIds.sort((id1, id2) => id1.localeCompare(id2));
      this.vocabularyId = vocIds[0];
    }
  }

  ngAfterViewInit() {
    this.updatePageInfo();
    if (this.highlightId) {
      setTimeout(() => this.table?.highlightById(this.highlightId!));
    }
  }

  setPageInfo(page : PageEvent) {
    let numPages = Math.max(1, Math.ceil(page.length / page.pageSize));
    this.pagesInfo = `${page.pageIndex + 1} of ${numPages}`;
  }

  private updatePageInfo() {
    setTimeout(() => {
      let paginator = this.paginator();
      if (paginator) {
        this.setPageInfo({
          length: paginator.length,
          pageIndex: paginator.pageIndex,
          pageSize: paginator.pageSize,
        });
      }
    });
  }

  ngOnChanges(changes : SimpleChanges) {
    if (this.activeVocabularyId) {
      this.vocabularyId = this.activeVocabularyId;
    }
    this.update();
    if (changes['highlightId'] && this.highlightId) {
      this.clearFilter();
      setTimeout(() => this.table?.highlightById(this.highlightId!));
    }
  }

  update() {
    let mapping = this.state().mapping;
    if (!this.vocabularyId || !mapping.vocabularies[this.vocabularyId]) {
      let vocIds = Object.keys(mapping.vocabularies);
      vocIds.sort((id1, id2) => id1.localeCompare(id2));
      this.vocabularyId = vocIds[0];
    }
    let codes = mapping.codes[this.vocabularyId] ?? {};
    this.vocabulary = mapping.vocabularies[this.vocabularyId];
    this.codes = Object.values(codes);
    this.codes.sort((c1, c2) => compareCodes(c1.id, c2.id));
    this.vocabularyIds = Object.keys(mapping.vocabularies).sort();
    this.updatePageInfo();
  }


  selectVocabulary(id : VocabularyId) {
    this.vocabularyId = id;
    this.paginator()?.firstPage();
    this.update();
    this.router.navigate([], { fragment: joinFragment('codes', id), replaceUrl: true });
  }

  setFilter(filter : Filter) {
    this.codesFilter = filter;
    this.updatePageInfo();
  }

  clearFilter() {
    this.setFilter(EMPTY_FILTER);
  }

  codesFacets = () : Facet[] =>
    [tagsFacet(canonicalTags(this.codes.flatMap(c => allMeanings(c).map(m => m.tag)))), conceptFacet];

  isCustom(id : VocabularyId) {
    return this.state().mapping.vocabularies[id].custom;
  }

  conceptName(id : ConceptId) : string {
    return this.state().mapping.concepts[id]?.name ?? "n/a"
  }

  enableCodes(rows : CodeRow[]) {
    this.setCodesEnabled(rows, true);
  }

  disableCodes(rows : CodeRow[]) {
    this.setCodesEnabled(rows, false);
  }

  private setCodesEnabled(rows : CodeRow[], enabled : boolean) {
    if (rows.length == 0) return;
    let codes = Object.entries(rowsVersions(rows));
    this.run.emit(new ops.SetCodesEnabled(this.vocabularyId, codes, enabled));
  }

  editTags(codes : CodeRow[]) {
    let tags = new Set(codes.filter(c => c.tag != null).map(c => c.tag));
    let tag = tags.size == 1 ? tags.values().next().value : null;
    let options = {
      data: {
        tag,
        heading: `${codes.length} code${codes.length == 1 ? '' : 's'}`,
        allowedTags: this.state().mapping.meta.allowedTags,
      },
      width: '40em',
    };
    this.dialog.open(TagsDialogComponent, options)
      .afterClosed().subscribe(tag => {
        if (tag !== undefined) {
          let codeTags = Object.fromEntries(
            Object.entries(rowsVersions(codes)).map(([codeId, versions]) => [codeId, { versions, tag }]));
          this.run.emit(new ops.CodesSetTag({[this.vocabularyId]: codeTags}));
        }
      });
  }

  oneOrMoreCustomCodes(codes : CodeRow[]) : boolean {
    return codes.length > 0 && codes.every(c => c.custom)
  }

  addCustomCodeDialog() {
    const dialogRef = this.dialog.open(CodeDialogComponent, {
      data: {
        code: {
          id: "",
          term: "",
          concept: "",
        },
        operation: "Create",
        concepts: Object.values(this.state().mapping.concepts),
        codeIds: Object.keys(this.state().mapping.codes[this.vocabularyId]),
        idEditable: true,
      }
    });
    dialogRef.afterClosed().subscribe(async data => {
      if (data === undefined) return;
      let versions = await this.customVersions(data.id);
      if (versions.length == 0) {
        alert(`Every version of ${this.vocabularyId} has the code ${data.id}, it cannot be a custom code`);
        return;
      }
      let code : Code = {
        id: data.id,
        custom: {enabled: true, tag: null, term: data.term, versions},
      };
      this.run.emit(new ops.AddCustomCode(this.vocabularyId, code, dialogConcepts(data.concept)));
    });
  }

  /** The versions of the vocabulary that lack the code */
  private async customVersions(codeId : CodeId) : Promise<VocabularyVersion[]> {
    let voc = this.state().mapping.vocabularies[this.vocabularyId];
    let versions = versionIds(voc);
    if (voc.custom) return versions;
    let found = await this.api.lookupCodes([codeId], this.vocabularyId);
    let imported = found.codes[codeId];
    let existing = imported === undefined ? [] : codeVersions(importedCode(codeId, imported));
    return versions.filter(x => !existing.includes(x));
  }

  editCustomCodeDialog() {
    if (this.selected().length != 1) {
      console.error("edit custom code only possible with one selected code");
      return;
    }
    let selected = this.selected()[0];
    if (!selected.custom) {
      console.error("edit custom code only possible with custom code");
      return;
    }
    let concept = WITHOUT_CONCEPT;
    let concepts = ops.customCodeConcepts(this.state().mapping, this.vocabularyId, selected.id);
    if (concepts.length > 1) {
      alert("The custom code is in several concepts and cannot be edited");
      return;
    }
    if (concepts.length == 1) {
      concept = concepts[0];
    }
    const dialogRef = this.dialog.open(CodeDialogComponent, {
      data: {
        code: {
          id: selected.id,
          term: selected.term,
          concept,
        },
        operation: "Save",
        concepts: Object.values(this.state().mapping.concepts),
        codeIds: Object.keys(this.state().mapping.codes[this.vocabularyId]),
        idEditable: false,
      }
    });
    dialogRef.afterClosed().subscribe(data => {
      if (data !== undefined) {
        this.run.emit(new ops.EditCustomCode(this.vocabularyId, selected.id, data.term, dialogConcepts(data.concept)));
      }
    });
  }

  removeCustomCode(rows : CodeRow[]) {
    let codeIds = new Set(rows.filter(r => r.custom).map(r => r.id));
    for (let codeId of codeIds) {
      this.run.emit(new ops.RemoveCustomCode(this.vocabularyId, codeId)
        .withAfterRunCallback(() => {
          this.table.unselect(codeId);
        }));
    }
  }

  showDescendants(parents : CodeRow[]) {
    let parentIds = Array.from(new Set(parents.map(c => c.id)));
    let versionCodes : { [key : VocabularyVersion] : CodeId[] } = {};
    for (let [id, versions] of Object.entries(rowsVersions(parents))) {
      for (let version of new Set(versions)) {
        (versionCodes[version] ??= []).push(id);
      }
    }
    this.api.descendants(this.vocabularyId, versionCodes)
      .subscribe(descs => {
        let { codes, codeParents } = codesParents(descs);
        let data = {
          title: `Descendants of ${parentIds.join(", ")}`,
          vocabularyId: this.vocabularyId,
          codes,
          codeParents,
          state: this.state(),
        };
        this.dialog.open(CodesDialogComponent, { data });
      });
  }

  importCustomCodeDialog() {
  }

  numCodes(vocId : VocabularyId) : number {
    return Object.keys(this.state().mapping.codes[vocId]).length
  }
}

function dialogConcepts(concept : string) : ConceptId[] {
  return concept == WITHOUT_CONCEPT ? [] : [concept];
}

/** The versions of the rows by code */
function rowsVersions(rows : CodeRow[]) : { [key : CodeId] : VocabularyVersion[] } {
  let versions : { [key : CodeId] : VocabularyVersion[] } = {};
  for (let row of rows) {
    (versions[row.id] ??= []).push(...row.versions);
  }
  return versions;
}

function codesParents(descs : Descendants) : { codes : Code[], codeParents : { [key : CodeId] : Set<CodeId> } } {
  let codes : Code[] = [];
  let codeParents : { [key : CodeId] : Set<CodeId> } = {};
  for (let parent in descs) {
    for (let code of descs[parent]) {
      if (codeParents.hasOwnProperty(code.id)) {
        continue;
      }
      if (codeParents[code.id] === undefined) {
        codeParents[code.id] = new Set();
        codes.push(code);
      }
      codeParents[code.id].add(parent);
    }
  }
  codes.sort((c1, c2) => {
    let p1 = Array.from(codeParents[c1.id] ?? []).join("-");
    let p2 = Array.from(codeParents[c2.id] ?? []).join("-");
    let cmp = p1.localeCompare(p2);
    return cmp != 0 ? cmp : compareCodes(c1.id, c2.id);
  });
  return { codes, codeParents };
}
