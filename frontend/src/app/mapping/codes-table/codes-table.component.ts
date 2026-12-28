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

import { Input, Output, Component, SimpleChanges, EventEmitter, ViewChild, ElementRef } from '@angular/core';
import { MatDialog } from '@angular/material/dialog';
import { MatTableDataSource } from '@angular/material/table';
import { MatSort } from '@angular/material/sort';
import { MatPaginator } from '@angular/material/paginator';
import { SelectionModel } from '@angular/cdk/collections';
import { ReviewsDialogComponent } from '../reviews-dialog/reviews-dialog.component';
import { Code, CodeId, CodeView, codeView, VocabularyId } from '../mapping-data';
import { CodeRow } from '../mapping';
import { AllTopics, TopicsInfo, ReviewOperation, ReviewData } from '../review';
import { Router } from '@angular/router';
import { MappingState } from '../mapping-state';
import { navigateFragmentFromClick, nextSelectedRow, scrollToRow } from '../navigate';
import { EMPTY_FILTER, Facet, Filter, TAGS_FACET, filterKey, matchesFilter, tagValue } from '../filter';

export const CONCEPT_FACET = 'concept';

export const conceptFacet : Facet = {
  key: CONCEPT_FACET,
  label: 'Concept',
  options: [
    { value: 'with', label: 'With concept' },
    { value: 'without', label: 'Without concept' },
  ],
};

@Component({
    selector: 'codes-table',
    templateUrl: './codes-table.component.html',
    styleUrls: ['./codes-table.component.scss'],
    standalone: false
})
export class CodesTableComponent {
  @Input() vocabularyId! : VocabularyId;
  @Input() state! : MappingState;
  @Input() filter : Filter = EMPTY_FILTER;
  @Input() codes : Code[] = [];
  @Input() codeParents : null | { [key : CodeId] : Set<CodeId> } = null;
  @Input() showConcepts : boolean = true;
  @Input() showTags : boolean = true;
  @Input() allTopics : AllTopics | null = null;
  @Input() reviewData : ReviewData | null = null;
  @Input() userCanEdit : boolean = false;
  @Input() conceptsShowNavigate : boolean = false;
  @Input() paginator : MatPaginator | null = null;
  @Output() reviewRun : EventEmitter<ReviewOperation> = new EventEmitter();
  @Output() selected : EventEmitter<CodeRow[]> = new EventEmitter();
  @Output() numFiltered : EventEmitter<number> = new EventEmitter();
  @ViewChild(MatSort) sort! : MatSort;

  dataSource = new MatTableDataSource<CodeRow>();
  columns : string[] = [];
  selection = new SelectionModel<CodeRow>(true, []);
  showVersions = false;
  highlightedId: string | null = null;
  private lastHighlightedId: string | null = null;
  allTopicsObj : { allTopics : AllTopics } = { allTopics: new AllTopics() };

  constructor(
    public dialog : MatDialog,
    private el: ElementRef,
    private router : Router,
  ) {
    this.selection.changed.subscribe(s => this.selected.emit(this.getSelectedFilteredCodes()));
    this.dataSource.connect().subscribe(() => this.numFiltered.emit(this.dataSource.filteredData.length));
    this.dataSource.filterPredicate = (row, _filter) =>
      matchesFilter(this.filter, row.id + ' ' + row.term + ' ' + this.conceptNames(row), {
        [TAGS_FACET]: tagValue(row.tag),
        [CONCEPT_FACET]: [
          ...(row.concepts.length > 0 ? ['with'] : []),
          ...(row.unassigned || row.concepts.length == 0 ? ['without'] : []),
        ],
      });
  }

  trackByKey = (_index : number, row : CodeRow) => row.key;

  private conceptNames(row : CodeRow) : string {
    return row.concepts.map(id => this.state.mapping.concepts[id]?.name ?? id).join(',');
  }

  ngAfterViewInit() {
    this.dataSource.sort = this.sort;
    this.dataSource.sortingDataAccessor = (item : any, property : string) => {
      switch (property) {
        case 'code': return item.id;
        case 'versions': return item.versions.join(' ');
        case 'concepts': return this.conceptNames(item);
        default: return item[property];
      }
    };
  }

  ngOnChanges(changes : SimpleChanges) {
    if (changes['paginator'] !== undefined) {
      this.dataSource.paginator = this.paginator;
    }
    if (changes['allTopics'] !== undefined) {
      this.allTopicsObj.allTopics = changes['allTopics'].currentValue;
    }
    if (changes['filter'] !== undefined) {
      this.dataSource.filter = filterKey(this.filter);
      this.selected.emit(this.getSelectedFilteredCodes());
    }
    if (changes['vocabularyId']) {
      this.selection.clear();
    }
    if (changes['codes'] || changes['state']) {
      const rows = this.state.mapping.codesRows(this.vocabularyId, this.codes);
      const selectedKeys = new Set(this.selection.selected.map(r => r.key));
      this.dataSource.data = rows;
      this.showVersions = (this.state.mapping.vocabularies[this.vocabularyId]?.versions.length ?? 0) > 1;
      if (selectedKeys.size > 0) {
        const toReselect = rows.filter(r => selectedKeys.has(r.key));
        this.selection.clear();
        if (toReselect.length > 0) {
          this.selection.select(...toReselect);
        }
      }
    }
    let tag = this.showTags ? ["tag"] : [];
    let parents = this.codeParents == null ? [] : ["parents"];
    let concepts = this.showConcepts ? ["concepts"] : [];
    let comments = this.allTopics == null ? [] : ["comments"];
    let versions = this.showVersions ? ["versions"] : [];
    this.columns = [["select", "code"], versions, tag, comments, concepts, parents].flat();
  }

  getSelectedFilteredCodes() {
    const filteredKeys = new Set(this.dataSource.filteredData.map(r => r.key));
    return this.selection.selected.filter(r => filteredKeys.has(r.key));
  }

  onNavigateClick(event : MouseEvent) {
    navigateFragmentFromClick(this.router, event);
  }

  topics(codeId : CodeId) {
    return this.allTopics?.byCode[this.vocabularyId]?.[codeId] ?? new TopicsInfo();
  }

  isAllFilteredSelected() {
    return this.dataSource.filteredData.length <= this.selection.selected.length &&
      this.dataSource.filteredData.every(c => this.selection.isSelected(c));
  }

  toggleSelectAll() {
    if (this.isAllFilteredSelected()) {
      this.selection.clear();
    } else {
      this.selection.select(...this.dataSource.filteredData);
    }
  }

  selectByIds(ids: string[]) {
    this.selection.clear();
    const idSet = new Set(ids);
    const toSelect = this.dataSource.data.filter(c => idSet.has(c.id));
    if (toSelect.length > 0) {
      this.selection.select(...toSelect);
    }
  }

  highlightById(id: string) {
    this.lastHighlightedId = id;
    scrollToRow(this.el, this.dataSource, 'data-code-id', id);
    this.highlightedId = id;
    setTimeout(() => { this.highlightedId = null; }, 1000);
  }

  highlightNextSelected() {
    let row = nextSelectedRow(this.dataSource, this.selection.selected, this.lastHighlightedId);
    if (row) this.highlightById(row.id);
  }

  unselect(codeId : CodeId) {
    this.selection.deselect(...this.selection.selected.filter(r => r.id == codeId));
  }

  parents(id : CodeId) : CodeView[] {
    let codes = this.state.mapping.codes[this.vocabularyId] ?? {};
    return Array.from(this.codeParents?.[id] ?? [])
      .map(id => codes[id])
      .filter(c => c != null)
      .map(c => codeView(c, this.state.mapping.order(this.vocabularyId)));
  }

  selectAllCustomCodes() {
    this.selection.setSelection(...this.dataSource.data.filter(row => row.custom));
  }

  showReviews(code : CodeId) {
    if (this.state != null) {
      let mappingCode = this.state.mapping.codes[this.vocabularyId]?.[code];
      let order = this.state.mapping.order(this.vocabularyId);
      let codeName = mappingCode ? codeView(mappingCode, order).term : "unknown";
      this.dialog.open(ReviewsDialogComponent, {
        width: '80em',
        data: {
          heading: `Review ${code}: ${codeName}`,
          voc: this.vocabularyId,
          code: code,
          allTopicsObj: this.allTopicsObj,
          data: this.reviewData,
          userIsEditor: this.userCanEdit,
          run: this.reviewRun,
        }
      });
    }
  }
}
