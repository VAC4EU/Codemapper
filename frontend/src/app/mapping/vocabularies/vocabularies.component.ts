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
  Input,
  Output,
  Component,
  EventEmitter,
  ViewChild,
  TemplateRef,
  computed,
  input,
  SimpleChanges,
} from '@angular/core';
import { MatDialog, MatDialogRef } from '@angular/material/dialog';
import { map } from 'rxjs';
import { VocabulariesDialogComponent } from '../vocabularies-dialog/vocabularies-dialog.component';
import { VocabulariesTableComponent } from '../vocabularies-table/vocabularies-table.component';
import { CustomVocabularyDialogComponent } from '../custom-vocabulary-dialog/custom-vocabulary-dialog.component';
import { ApiService } from '../api.service';
import { compareVocabularies, DEFAULT_CUSTOM_VERSION, Vocabulary } from '../mapping-data';
import { Mapping } from '../mapping';
import * as ops from '../operations';

@Component({
  selector: 'vocabularies',
  templateUrl: './vocabularies.component.html',
  styleUrls: ['./vocabularies.component.scss'],
  standalone: false,
})
export class VocabulariesComponent {
  mapping = input.required<Mapping>();
  @Output() run = new EventEmitter<ops.Operation>();
  @Input() userCanEdit: boolean = false;
  @ViewChild('table') table!: VocabulariesTableComponent;
  vocabularies = computed(() => {
    let vocs = Object.values(this.mapping().vocabularies);
    vocs.sort(compareVocabularies);
    return vocs;
  });
  dialogRef: MatDialogRef<any, any> | null = null;
  constructor(private dialog: MatDialog, private api: ApiService) {}

  ngOnChanges(changes : SimpleChanges) {
    if (this.table) {
      let selectedIds = this.table.selection.selected.map((v) => v.id);
      this.table.selection.clear();
      let selected = this.vocabularies().filter((v) => selectedIds.includes(v.id));
      this.table.selection.select(...selected);
    }
  }

  delete(vocs: Vocabulary[]) {
    this.run.emit(new ops.DeleteVocabularies(vocs.map((v) => v.id)));
    this.table.selection.clear();
  }

  addStandard() {
    let vocIds = new Set(this.vocabularies().map((v) => v.id));
    this.api
      .vocabularies()
      .pipe(
        map((vocs) => {
          return Object.values(vocs).filter((v) => !vocIds.has(v.id));
        })
      )
      .subscribe((vocs) => {
        vocs.sort(compareVocabularies);
        return this.dialog
          .open(VocabulariesDialogComponent, { data: { vocabularies: vocs } })
          .afterClosed()
          .subscribe(async (vocs) => {
            if (vocs == null) return;
            let cuis = Object.keys(this.mapping().concepts);
            let vocIds = (vocs as Vocabulary[]).map((v) => v.id);
            let { concepts, codes } = await this.api.concepts(
              cuis,
              vocIds,
              this.mapping().meta
            );
            let conceptCodes = Object.fromEntries(
              Object.entries(concepts).map(([cui, concept]) => [
                cui,
                Object.fromEntries(
                  Object.entries(concept.codes).map(([vocId, codeIds]) => [
                    vocId,
                    Array.from(codeIds).map(
                      ([codeId, versions]): [string, string[]] => [codeId, Array.from(versions)],
                    ),
                  ])
                ),
              ])
            );
            let codes1 = Object.fromEntries(
              Object.entries(codes).map(([vocId, codes]) => [
                vocId,
                Object.values(codes),
              ])
            );
            this.run.emit(new ops.AddVocabularies(vocs, codes1, conceptCodes));
          });
      });
  }

  createCustom() {
    this.dialog
      .open(CustomVocabularyDialogComponent, {
        data: {
          title: 'Create custom vocabulary',
          id: '',
          description: '',
          version: DEFAULT_CUSTOM_VERSION,
        },
      })
      .afterClosed()
      .subscribe((data) => {
        if (data === undefined) return;
        let version = data.version.trim() || DEFAULT_CUSTOM_VERSION;
        let voc: Vocabulary = {
          id: data.id,
          description: data.description.trim() || null,
          custom: true,
          versions: [{ version, origin: 'custom' }],
        };
        this.run.emit(new ops.AddVocabularies([voc], {}, {}));
      });
  }

  editCustom(voc: Vocabulary) {
    let oldId = voc.id;
    this.dialog
      .open(CustomVocabularyDialogComponent, {
        data: {
          title: 'Edit custom vocabulary ' + voc.id,
          id: voc.id,
          description: voc.description ?? '',
        },
      })
      .afterClosed()
      .subscribe((data) => {
        if (data === undefined) return;
        let edited: Vocabulary = {
          ...voc,
          id: data.id,
          description: data.description.trim() || null,
        };
        let op = new ops.EditVocabulary(oldId, edited);
        this.run.emit(op);
      });
  }
}
